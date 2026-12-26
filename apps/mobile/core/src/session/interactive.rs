//! At most one unanswered keyboard-interactive question per SSH login.
//! A dropped receiver means authentication timed out or was cancelled.
use std::sync::{Arc, Mutex};

use serde::Serialize;
use termferry_ssh::{Auth, Challenge};
use tokio::sync::oneshot;
use zeroize::{Zeroize, Zeroizing};

use super::Event;

#[derive(Serialize)]
pub(crate) struct Prompt {
    text: String,
    echo: bool,
}

struct Pending {
    token: String,
    count: usize,
    event: Option<Event>,
    reply: oneshot::Sender<Vec<String>>,
}

#[derive(Clone, Default)]
pub(crate) struct Interactive(Arc<Mutex<Option<Pending>>>);

impl Interactive {
    pub(crate) fn auth(&self) -> Auth {
        let state = self.clone();
        Auth::KeyboardInteractive(Arc::new(move |question| state.ask(question)))
    }

    fn ask(&self, question: Challenge) -> oneshot::Receiver<Vec<String>> {
        let (reply, receiver) = oneshot::channel();
        // Transport already limits the number of prompts and authentication
        // time. Bound untrusted text before crossing the mobile JSON bridge.
        let count = question.prompts.len();
        if !(1..=32).contains(&count)
            || question.name.len() > 1024
            || question.instructions.len() > 16 * 1024
            || question.prompts.iter().any(|(text, _)| text.len() > 4096)
        {
            return receiver;
        }
        let mut nonce = [0; 16];
        if getrandom::fill(&mut nonce).is_err() {
            return receiver;
        }
        let token = format!("{:032x}", u128::from_le_bytes(nonce));
        let prompts = question
            .prompts
            .into_iter()
            .map(|(text, echo)| Prompt { text, echo })
            .collect();
        if let Ok(mut state) = self.0.lock() {
            *state = Some(Pending {
                event: Some(Event::Challenge {
                    challenge: token.clone(),
                    name: question.name,
                    instructions: question.instructions,
                    prompts,
                }),
                token,
                count,
                reply,
            });
        }
        receiver
    }

    pub(super) fn next(&self) -> Option<Event> {
        let mut state = self.0.lock().ok()?;
        let pending = state.as_mut()?;
        if pending.reply.is_closed() {
            *state = None;
            return None;
        }
        pending.event.take()
    }

    pub(super) fn answer(
        &self,
        token: &str,
        mut answers: Zeroizing<Vec<String>>,
    ) -> Result<(), &'static str> {
        let mut state = self.0.lock().map_err(|_| "busy")?;
        let pending = state.as_ref().ok_or("invalid")?;
        if pending.token != token
            || pending.event.is_some()
            || pending.count != answers.len()
            || answers
                .iter()
                .any(|s| s.len() > 16 * 1024 || s.contains(char::is_control))
            || answers.iter().map(String::len).sum::<usize>() > 64 * 1024
        {
            return Err("invalid");
        }
        let pending = state.take().ok_or("invalid")?;
        drop(state);
        pending
            .reply
            .send(std::mem::take(&mut *answers))
            .map_err(|mut late| {
                late.zeroize();
                "closed"
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot::error::TryRecvError;

    fn question(count: usize) -> Challenge {
        Challenge {
            name: String::new(),
            instructions: String::new(),
            prompts: vec![("Verification code".into(), false); count],
        }
    }

    #[test]
    fn bounded_questions_and_replies_keep_the_active_round_intact() {
        let state = Interactive::default();
        let mut large = question(1);
        large.instructions = "x".repeat(16 * 1024 + 1);
        for refused in [large, question(0), question(33)] {
            assert_eq!(state.ask(refused).try_recv(), Err(TryRecvError::Closed));
            assert!(state.next().is_none());
        }
        let mut receiver = state.ask(question(5));
        let Some(Event::Challenge { challenge, .. }) = state.next() else {
            panic!()
        };
        assert!(state.next().is_none());
        for answers in [
            vec![
                "x".repeat(16 * 1024 + 1),
                "".into(),
                "".into(),
                "".into(),
                "".into(),
            ],
            vec!["x".repeat(16 * 1024); 5],
            vec!["one\ntwo".into(); 5],
        ] {
            assert_eq!(
                state.answer(&challenge, Zeroizing::new(answers)),
                Err("invalid")
            );
        }
        let blank = || Zeroizing::new(vec![String::new(); 5]);
        state.answer(&challenge, blank()).unwrap();
        assert_eq!(receiver.try_recv().unwrap(), vec![String::new(); 5]);
        assert_eq!(state.answer(&challenge, blank()), Err("invalid"));
    }

    #[test]
    fn timed_out_or_aborted_login_discards_queued_and_late_replies() {
        let state = Interactive::default();
        drop(state.ask(question(1)));
        assert!(state.next().is_none());
        let receiver = state.ask(question(1));
        let Some(Event::Challenge { challenge, .. }) = state.next() else {
            panic!()
        };
        drop(receiver);
        assert_eq!(
            state.answer(&challenge, Zeroizing::new(vec!["late".into()])),
            Err("closed")
        );
        assert!(state.next().is_none());
    }
}
