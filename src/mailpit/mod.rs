use std::borrow::Cow;

use testcontainers::{
    core::{
        wait::HttpWaitStrategy, CmdWaitFor, ContainerPort, ContainerState, ExecCommand,
        ImageSelection, WaitFor,
    },
    Image, TestcontainersError,
};

const NAME: &str = "axllent/mailpit";
const TAG: &str = "v1.35.1";
const DIGEST: &str = "sha256:1f1a10999bb1ff72519f4d2693b1e08d878dd90f3beeb6abb5ecf1889f960721";
/// Longest user name or password Mailpit accepts, in bytes.
const MAX_CREDENTIAL_LEN: usize = 1024;

/// Port of the Mailpit SMTP server.
pub const MAILPIT_SMTP_PORT: ContainerPort = ContainerPort::Tcp(1025);

/// Port of the Mailpit web UI and REST API.
///
/// Read the mapped host port with `get_host_port_ipv4(MAILPIT_HTTP_PORT)` on the started
/// container.
pub const MAILPIT_HTTP_PORT: ContainerPort = ContainerPort::Tcp(8025);

/// Module to work with [`Mailpit`] inside of tests.
///
/// Starts a Mailpit server based on the official [`Mailpit docker image`]. Mailpit accepts mail on
/// an SMTP port and keeps it in memory, so tests can read it back through the REST API
/// (`GET /api/v1/messages`). The module waits until `GET /readyz` answers `200` and the SMTP
/// port accepts connections.
///
/// By default any SMTP client is accepted. [`Mailpit::with_smtp_auth`] requires a user name and
/// password instead.
///
/// # Example
/// ```
/// use testcontainers_modules::{
///     mailpit::{self, Mailpit},
///     testcontainers::runners::SyncRunner,
/// };
///
/// let node = Mailpit::default().start().unwrap();
/// let host = node.get_host().unwrap();
/// let smtp_port = node.get_host_port_ipv4(mailpit::MAILPIT_SMTP_PORT).unwrap();
/// let api_url = format!(
///     "http://{host}:{}/api/v1",
///     node.get_host_port_ipv4(mailpit::MAILPIT_HTTP_PORT).unwrap()
/// );
/// // send mail to `host:smtp_port`, then read it from `api_url`
/// ```
///
/// [`Mailpit`]: https://mailpit.axllent.org/
/// [`Mailpit docker image`]: https://hub.docker.com/r/axllent/mailpit
#[derive(Debug, Clone, Default)]
pub struct Mailpit {
    smtp_auth: Option<(String, String)>,
}

impl Mailpit {
    /// Requires SMTP clients to log in with this user name and password.
    ///
    /// Mailpit only offers SMTP authentication over TLS unless insecure authentication is
    /// allowed, so this also sets `MP_SMTP_AUTH_ALLOW_INSECURE`.
    ///
    /// # Panics
    ///
    /// Mailpit reads the credentials from `MP_SMTP_AUTH` as whitespace-separated `user:password`
    /// pairs, so this panics if the user name or password contains whitespace, or the user name
    /// contains `:` or starts with `#` (which Mailpit reads as a comment). Mailpit would otherwise
    /// refuse to start. It also panics if either value is longer than 1024 bytes, which Mailpit
    /// rejects on every login, or if the password starts with `{` or `$`, which Mailpit reads as
    /// the marker of an encoded password (such as `{PLAIN}`, `{SHA}` or `$2y$`), so the
    /// password would not match as written.
    pub fn with_smtp_auth(mut self, user: impl Into<String>, password: impl Into<String>) -> Self {
        let (user, password) = (user.into(), password.into());
        assert!(
            !user.contains(|c: char| c.is_whitespace() || c == ':'),
            "Mailpit SMTP user names can't contain whitespace or ':'"
        );
        assert!(
            !user.starts_with('#'),
            "Mailpit SMTP user names can't start with '#'"
        );
        assert!(
            !password.contains(char::is_whitespace),
            "Mailpit SMTP passwords can't contain whitespace"
        );
        assert!(
            !password.starts_with(['{', '$']),
            "Mailpit SMTP passwords can't start with '{{' or '$'"
        );
        assert!(
            user.len() <= MAX_CREDENTIAL_LEN && password.len() <= MAX_CREDENTIAL_LEN,
            "Mailpit SMTP user names and passwords can't be longer than 1024 bytes"
        );
        self.smtp_auth = Some((user, password));
        self
    }
}

impl Image for Mailpit {
    fn name(&self) -> &str {
        NAME
    }

    fn image_selection(&self) -> ImageSelection {
        ImageSelection::TagAndDigest {
            tag: TAG.into(),
            digest: DIGEST.into(),
        }
    }

    fn ready_conditions(&self) -> Vec<WaitFor> {
        // `/readyz` only covers the web server; `exec_after_start` waits for the SMTP port.
        vec![WaitFor::http(
            HttpWaitStrategy::new("/readyz")
                .with_port(MAILPIT_HTTP_PORT)
                .with_expected_status_code(200_u16),
        )]
    }

    fn exec_after_start(
        &self,
        _cs: ContainerState,
    ) -> Result<Vec<ExecCommand>, TestcontainersError> {
        // The SMTP server starts separately from the web server, so wait until its port accepts
        // connections.
        Ok(vec![ExecCommand::new([
            "sh",
            "-c",
            "until nc -z 127.0.0.1 1025; do sleep 0.1; done",
        ])
        .with_cmd_ready_condition(CmdWaitFor::exit_code(0))])
    }

    fn env_vars(
        &self,
    ) -> impl IntoIterator<Item = (impl Into<Cow<'_, str>>, impl Into<Cow<'_, str>>)> {
        let mut vars: Vec<(&str, String)> = Vec::new();
        if let Some((user, password)) = &self.smtp_auth {
            vars.push(("MP_SMTP_AUTH", format!("{user}:{password}")));
            vars.push(("MP_SMTP_AUTH_ALLOW_INSECURE", "true".to_owned()));
        }
        vars
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[MAILPIT_SMTP_PORT, MAILPIT_HTTP_PORT]
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use testcontainers::runners::AsyncRunner;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::TcpStream,
    };

    use super::*;

    /// Sends one SMTP command and returns the final reply line.
    async fn command(
        reader: &mut BufReader<TcpStream>,
        line: Option<&str>,
    ) -> Result<String, Box<dyn std::error::Error + 'static>> {
        if let Some(line) = line {
            reader
                .get_mut()
                .write_all(format!("{line}\r\n").as_bytes())
                .await?;
        }
        loop {
            let mut reply = String::new();
            reader.read_line(&mut reply).await?;
            // multi-line replies use "250-" for all but the last line
            if reply.len() < 4 || reply.as_bytes()[3] != b'-' {
                return Ok(reply);
            }
        }
    }

    async fn send_mail(
        host: &str,
        port: u16,
        auth: Option<&str>,
    ) -> Result<String, Box<dyn std::error::Error + 'static>> {
        let mut smtp = BufReader::new(TcpStream::connect((host, port)).await?);
        assert!(command(&mut smtp, None).await?.starts_with("220"));
        assert!(command(&mut smtp, Some("EHLO test"))
            .await?
            .starts_with("250"));
        if let Some(auth) = auth {
            let reply = command(&mut smtp, Some(&format!("AUTH PLAIN {auth}"))).await?;
            if !reply.starts_with("235") {
                return Ok(reply);
            }
        }
        let reply = command(&mut smtp, Some("MAIL FROM:<sender@example.com>")).await?;
        if !reply.starts_with("250") {
            return Ok(reply);
        }
        assert!(command(&mut smtp, Some("RCPT TO:<receiver@example.com>"))
            .await?
            .starts_with("250"));
        assert!(command(&mut smtp, Some("DATA")).await?.starts_with("354"));
        let reply = command(
            &mut smtp,
            Some(
                "To: receiver@example.com\r\nSubject: Hello from testcontainers\r\n\r\nIt works.\r\n.",
            ),
        )
        .await?;
        command(&mut smtp, Some("QUIT")).await?;
        Ok(reply)
    }

    #[tokio::test]
    async fn mailpit_captures_mail() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = Mailpit::default().start().await?;
        let host = node.get_host().await?.to_string();
        let smtp_port = node.get_host_port_ipv4(MAILPIT_SMTP_PORT).await?;
        let api = format!(
            "http://{host}:{}/api/v1/messages",
            node.get_host_port_ipv4(MAILPIT_HTTP_PORT).await?
        );

        let reply = send_mail(&host, smtp_port, None).await?;
        assert!(reply.starts_with("250"), "unexpected reply: {reply}");

        let messages: Value = reqwest::get(&api).await?.error_for_status()?.json().await?;
        assert_eq!(messages["total"], 1);
        assert_eq!(
            messages["messages"][0]["Subject"],
            "Hello from testcontainers"
        );
        assert_eq!(
            messages["messages"][0]["To"][0]["Address"],
            "receiver@example.com"
        );
        Ok(())
    }

    #[tokio::test]
    async fn mailpit_smtp_auth() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = Mailpit::default()
            .with_smtp_auth("user", "secret")
            .start()
            .await?;
        let host = node.get_host().await?.to_string();
        let smtp_port = node.get_host_port_ipv4(MAILPIT_SMTP_PORT).await?;

        // without logging in the server refuses the sender
        let refused = send_mail(&host, smtp_port, None).await?;
        assert!(refused.starts_with("530"), "unexpected reply: {refused}");

        // "\0user\0secret" in base64
        let accepted = send_mail(&host, smtp_port, Some("AHVzZXIAc2VjcmV0")).await?;
        assert!(accepted.starts_with("250"), "unexpected reply: {accepted}");
        Ok(())
    }

    #[test]
    #[should_panic(expected = "passwords can't contain whitespace")]
    fn smtp_auth_rejects_a_password_with_whitespace() {
        let _ = Mailpit::default().with_smtp_auth("user", "two words");
    }

    #[test]
    #[should_panic(expected = "user names can't contain whitespace or ':'")]
    fn smtp_auth_rejects_a_user_with_a_colon() {
        let _ = Mailpit::default().with_smtp_auth("us:er", "secret");
    }

    #[test]
    fn smtp_auth_rejects_passwords_with_an_encoding_prefix() {
        for password in [
            "{PLAIN}secret",
            "{SHA}abcd",
            "{SSHA}abcd",
            "$apr1$x$y",
            "$2y$05$abc",
        ] {
            let rejected = std::panic::catch_unwind(|| {
                let _ = Mailpit::default().with_smtp_auth("user", password);
            });
            assert!(rejected.is_err(), "{password} was accepted");
        }
    }

    #[test]
    #[should_panic(expected = "can't be longer than 1024 bytes")]
    fn smtp_auth_rejects_a_password_longer_than_1024_bytes() {
        let _ = Mailpit::default().with_smtp_auth("user", "a".repeat(1025));
    }

    #[test]
    fn smtp_auth_accepts_a_password_of_1024_bytes() {
        let _ = Mailpit::default().with_smtp_auth("user", "a".repeat(1024));
    }

    #[test]
    #[should_panic(expected = "user names can't start with '#'")]
    fn smtp_auth_rejects_a_user_starting_with_a_hash() {
        let _ = Mailpit::default().with_smtp_auth("#user", "secret");
    }
}
