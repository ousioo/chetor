//! Browser credentials and bounded, in-memory sessions.
use ring::{
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    collections::HashMap,
    fs, io,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const ITERATIONS: u32 = 600_000;
const SESSION_LIFETIME: Duration = Duration::from_secs(8 * 60 * 60);
const MAX_SESSIONS: usize = 32;
const MAX_ATTEMPTS: usize = 5;
const ATTEMPT_WINDOW: Duration = Duration::from_secs(60);

#[derive(Default)]
struct State {
    sessions: HashMap<String, (Instant, String)>,
    attempts: Vec<Instant>,
}
pub(crate) struct WebAuth {
    path: PathBuf,
    state: Mutex<State>,
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LoginError {
    Invalid,
    RateLimited,
    Unavailable,
}

fn encode(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}
fn decode(value: &str) -> Option<Vec<u8>> {
    if value.len() % 2 != 0 || !value.is_ascii() {
        return None;
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect()
}
fn valid_username(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

pub(crate) fn set_credentials(root: &Path, username: &str, password: &str) -> io::Result<()> {
    if !valid_username(username)
        || password.len() < 12
        || password.len() > 1024
        || password.contains(['\n', '\r'])
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "username invalid or password must contain 12–1024 bytes",
        ));
    }
    let rng = SystemRandom::new();
    let mut salt = [0; 16];
    rng.fill(&mut salt)
        .map_err(|_| io::Error::other("randomness unavailable"))?;
    let mut hash = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(ITERATIONS).unwrap(),
        &salt,
        password.as_bytes(),
        &mut hash,
    );
    let dir = root.join("config");
    fs::create_dir_all(&dir)?;
    let path = dir.join("web-auth");
    let tmp = dir.join(format!(
        ".web-auth-{}-{}",
        std::process::id(),
        encode(&salt)
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        use std::io::Write;
        let mut file = options.open(&tmp)?;
        writeln!(file, "v1\n{username}\n{}\n{}", encode(&salt), encode(&hash))?;
        file.sync_all()?;
        fs::rename(&tmp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
impl WebAuth {
    pub fn new(root: &Path) -> Self {
        Self {
            path: root.join("config/web-auth"),
            state: Mutex::new(State::default()),
        }
    }
    fn credential(&self) -> io::Result<String> {
        fs::read_to_string(&self.path)
    }
    pub fn login(&self, username: &str, password: &str) -> Result<String, LoginError> {
        let mut state = self.state.lock().map_err(|_| LoginError::Unavailable)?;
        let now = Instant::now();
        state
            .attempts
            .retain(|at| now.duration_since(*at) < ATTEMPT_WINDOW);
        if state.attempts.len() >= MAX_ATTEMPTS {
            return Err(LoginError::RateLimited);
        }
        state.attempts.push(now);
        if password.len() > 1024 || !valid_username(username) {
            return Err(LoginError::Invalid);
        }
        let credential = self.credential().map_err(|_| LoginError::Unavailable)?;
        let mut parts = credential.lines();
        if parts.next() != Some("v1") {
            return Err(LoginError::Unavailable);
        }
        let expected = parts.next().ok_or(LoginError::Unavailable)?;
        let salt = decode(parts.next().ok_or(LoginError::Unavailable)?)
            .filter(|v| v.len() == 16)
            .ok_or(LoginError::Unavailable)?;
        let hash = decode(parts.next().ok_or(LoginError::Unavailable)?)
            .filter(|v| v.len() == 32)
            .ok_or(LoginError::Unavailable)?;
        if parts.next().is_some() {
            return Err(LoginError::Unavailable);
        }
        let verified = pbkdf2::verify(
            pbkdf2::PBKDF2_HMAC_SHA256,
            NonZeroU32::new(ITERATIONS).unwrap(),
            &salt,
            password.as_bytes(),
            &hash,
        )
        .is_ok();
        if !verified || expected != username {
            return Err(LoginError::Invalid);
        }
        state.sessions.retain(|_, (expiry, _)| *expiry > now);
        if state.sessions.len() >= MAX_SESSIONS {
            return Err(LoginError::Unavailable);
        }
        let mut bytes = [0; 32];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| LoginError::Unavailable)?;
        let session = encode(&bytes);
        state
            .sessions
            .insert(session.clone(), (now + SESSION_LIFETIME, credential));
        state.attempts.clear();
        Ok(session)
    }
    pub fn authorized(&self, token: &str) -> bool {
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        let Ok(current) = self.credential() else {
            return false;
        };
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        let now = Instant::now();
        state
            .sessions
            .retain(|_, (expires, version)| *expires > now && version == &current);
        state.sessions.contains_key(token)
    }
    pub fn logout(&self, token: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.sessions.remove(token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("chetor-web-auth-{label}-{}", std::process::id()))
    }
    #[test]
    fn credentials_sessions_expiry_and_password_change() {
        let root = root("sessions");
        let _ = fs::remove_dir_all(&root);
        set_credentials(&root, "operator", "synthetic-password-one").unwrap();
        let stored = fs::read_to_string(root.join("config/web-auth")).unwrap();
        assert!(!stored.contains("synthetic-password-one"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(root.join("config/web-auth"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let auth = WebAuth::new(&root);
        assert_eq!(
            auth.login("operator", "incorrect"),
            Err(LoginError::Invalid)
        );
        let session = auth.login("operator", "synthetic-password-one").unwrap();
        assert!(auth.authorized(&session));
        auth.logout(&session);
        assert!(!auth.authorized(&session));
        let expired = auth.login("operator", "synthetic-password-one").unwrap();
        auth.state
            .lock()
            .unwrap()
            .sessions
            .get_mut(&expired)
            .unwrap()
            .0 = Instant::now() - Duration::from_secs(1);
        assert!(!auth.authorized(&expired));
        let prior = auth.login("operator", "synthetic-password-one").unwrap();
        set_credentials(&root, "operator", "synthetic-password-two").unwrap();
        assert!(!auth.authorized(&prior));
        assert!(auth.login("operator", "synthetic-password-two").is_ok());
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn attempts_are_rate_limited() {
        let root = root("rate");
        let _ = fs::remove_dir_all(&root);
        set_credentials(&root, "operator", "synthetic-password-one").unwrap();
        let auth = WebAuth::new(&root);
        for _ in 0..MAX_ATTEMPTS {
            assert_eq!(auth.login("operator", "invalid"), Err(LoginError::Invalid));
        }
        assert_eq!(
            auth.login("operator", "synthetic-password-one"),
            Err(LoginError::RateLimited)
        );
        let _ = fs::remove_dir_all(root);
    }
}
