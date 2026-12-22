//! Bounded streams. The UI owns the stop handle; no PTY task owns an entity.
use std::{
    io::{Read, Write},
    sync::mpsc,
    thread,
    time::Duration,
};

use async_channel::{Receiver, Sender};
use portable_pty::{CommandBuilder, PtySize};
use termferry_ssh::Pty;
use tokio::sync::oneshot;

pub(crate) enum Command {
    Input(Vec<u8>),
    Resize(u16, u16),
}

pub(crate) enum Output {
    Bytes(Vec<u8>),
    Failure,
}

pub(crate) struct Connection {
    pub input: Sender<Command>,
    stop: Stop,
}

enum Stop {
    Remote { _guard: oneshot::Sender<()> },
    Local { _guard: mpsc::Sender<()> },
}

impl Connection {
    pub fn is_remote(&self) -> bool {
        matches!(self.stop, Stop::Remote { .. })
    }

    pub fn ssh(mut pty: Pty) -> (Self, Receiver<Output>) {
        let (input, commands) = async_channel::bounded(256);
        let (output, events) = async_channel::bounded(32);
        let (guard, cancel) = oneshot::channel();
        tokio::spawn(async move {
            // A closed view interrupts a pending write as well as a stalled recv.
            let failed = tokio::select! {
                biased;
                _ = cancel => false,
                result = relay(&mut pty,commands,&output) => result.is_err(),
            };
            if failed {
                let _ = output.send(Output::Failure).await;
            }
            drop(output);
            let _ = tokio::time::timeout(Duration::from_secs(2), pty.close()).await;
        });
        (
            Self {
                input,
                stop: Stop::Remote { _guard: guard },
            },
            events,
        )
    }

    pub fn local(shell: &str, term: &str) -> (Self, Receiver<Output>) {
        let shell = shell.trim().to_owned();
        let term = term.trim().to_owned();
        let (input, commands) = async_channel::bounded(256);
        let (output, events) = async_channel::bounded(32);
        let (guard, cancel) = mpsc::channel();
        thread::spawn(move || {
            if run_shell(commands, output.clone(), cancel, &shell, &term).is_err() {
                let _ = output.send_blocking(Output::Failure);
            }
        });
        (
            Self {
                input,
                stop: Stop::Local { _guard: guard },
            },
            events,
        )
    }
}

async fn relay(
    pty: &mut Pty,
    commands: Receiver<Command>,
    output: &Sender<Output>,
) -> anyhow::Result<()> {
    loop {
        tokio::select! {
            packet = pty.recv() => {
                let Some(bytes) = packet? else { break };
                if output.send(Output::Bytes(bytes)).await.is_err() { break }
            }
            command = commands.recv() => match command {
                Ok(Command::Input(v)) => pty.write(&v).await?,
                Ok(Command::Resize(cols,rows)) => pty.resize(cols.into(),rows.into()).await?,
                Err(_) => break,
            }
        }
    }
    Ok(())
}

fn run_shell(
    commands: Receiver<Command>,
    output: Sender<Output>,
    cancel: mpsc::Receiver<()>,
    shell: &str,
    term: &str,
) -> anyhow::Result<()> {
    let pair = portable_pty::native_pty_system().openpty(PtySize::default())?;
    // Interpret a configured shell as one executable path, including spaces.
    let mut command = match shell {
        "" | "default" => CommandBuilder::new_default_prog(),
        name => CommandBuilder::new(name),
    };
    // A GUI application on macOS starts with a minimal PATH. Preserve login
    // initialization for known shells without sending flags to custom programs.
    #[cfg(target_os = "macos")]
    if matches!(shell, "/bin/zsh" | "/bin/bash" | "/bin/sh") {
        command.arg("-l");
    }
    command.env("TERM", terminal_type(term));
    command.env("COLORTERM", "truecolor");
    if let Some(home) = std::env::home_dir() {
        command.cwd(home);
    }
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let mut child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    thread::spawn(move || {
        let mut buffer = [0; 16384];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if output
                        .send_blocking(Output::Bytes(buffer[..n].to_vec()))
                        .is_err()
                    {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });
    // Keep blocking writes off the process reaper so a hung program does not
    // prevent closing a tab. Closing the queue also drops the master PTY.
    let queue = commands.clone();
    thread::spawn(move || {
        while let Ok(command) = queue.recv_blocking() {
            if queue.is_closed() {
                break;
            }
            match command {
                Command::Input(bytes) => {
                    if writer
                        .write_all(&bytes)
                        .and_then(|_| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
                Command::Resize(cols, rows) => {
                    let _ = pair.master.resize(PtySize {
                        cols,
                        rows,
                        ..PtySize::default()
                    });
                }
            }
        }
    });
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if cancel.recv_timeout(Duration::from_millis(100)) != Err(mpsc::RecvTimeoutError::Timeout) {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
    }
    commands.close();
    Ok(())
}

fn terminal_type(term: &str) -> &str {
    if (1..=64).contains(&term.len())
        && term
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._+".contains(&b))
    {
        term
    } else {
        "xterm-256color"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_type_falls_back_on_invalid_values() {
        assert_eq!(terminal_type("screen-256color"), "screen-256color");
        for value in ["", "xterm\0bad", "foo/bar", "xterm\n"] {
            assert_eq!(terminal_type(value), "xterm-256color");
        }
    }
}
