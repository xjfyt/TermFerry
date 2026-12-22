//! Optional operator-run read-only smoke check. No shell, uploads, logs of
//! paths or TOFU. Never run this against a host without prior authorization.
use anyhow::{Context, Result, ensure};
use std::env;
use termferry_ssh::{Auth, Config, connect};

fn required(field: &str) -> Result<String> {
    env::var(format!("TERMFERRY_TEST_SSH_{field}"))
        .with_context(|| format!("Missing SSH test field {field}"))
}

#[tokio::test]
#[ignore = "requires explicit host, independent host pin and local test identity"]
async fn pinned_sftp_read_only() -> Result<()> {
    ensure!(
        env::var_os("CI").is_none() && env::var_os("GITHUB_ACTIONS").is_none(),
        "Live SSH tests are not allowed in CI"
    );
    let config = Config {
        host: required("HOST")?,
        port: required("PORT")?.parse()?,
        username: required("USER")?,
        fingerprint: required("PIN")?,
        auth: Auth::KeyFile {
            path: required("KEY")?.into(),
            passphrase: None,
        },
    };
    let session = connect(&config).await?;
    let sftp = session.sftp().await?;
    let result = sftp.canonicalize(".").await;
    sftp.close().await?;
    session.disconnect().await?;
    result?;
    Ok(())
}
