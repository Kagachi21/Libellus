//! Where token material lives: the OS keychain, behind one trait.
//!
//! `TokenStore` is the only path token material takes out of this crate. The
//! default build links no OS keychain backend, so [`KeychainNotWired`] reports
//! that with the backend's name instead of silently keeping tokens in a file.
//! With `os-keychain`, `OsKeychain` uses the OS credential store.
//! `MemoryTokenStore` exists for tests and for a host that has not wired one.

use std::cell::RefCell;
use std::collections::HashMap;

use super::provider::NetRefusal;
use super::token::TokenPair;

/// Stores, loads and forgets tokens by provider and account.
///
/// A real implementation wraps the OS keychain (Keychain on macOS, Credential
/// Manager on Windows, Secret Service on Linux). No implementation here
/// serialises tokens: the trait moves `TokenPair` values directly.
pub trait TokenStore {
    fn store(&self, provider: &str, account: &str, tokens: &TokenPair) -> Result<(), NetRefusal>;
    fn load(&self, provider: &str, account: &str) -> Result<Option<TokenPair>, NetRefusal>;
    fn forget(&self, provider: &str, account: &str) -> Result<(), NetRefusal>;
}

/// An in-memory store for tests. Not persistent, and says so by name.
#[derive(Debug, Default)]
pub struct MemoryTokenStore {
    entries: RefCell<HashMap<(String, String), TokenPair>>,
}

impl MemoryTokenStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl TokenStore for MemoryTokenStore {
    fn store(&self, provider: &str, account: &str, tokens: &TokenPair) -> Result<(), NetRefusal> {
        self.entries
            .borrow_mut()
            .insert((provider.to_string(), account.to_string()), tokens.clone());
        Ok(())
    }

    fn load(&self, provider: &str, account: &str) -> Result<Option<TokenPair>, NetRefusal> {
        Ok(self
            .entries
            .borrow()
            .get(&(provider.to_string(), account.to_string()))
            .cloned())
    }

    fn forget(&self, provider: &str, account: &str) -> Result<(), NetRefusal> {
        self.entries
            .borrow_mut()
            .remove(&(provider.to_string(), account.to_string()));
        Ok(())
    }
}

/// The OS keychain backend is not linked in this build.
///
/// Naming the backend (`Keychain`, `Credential Manager`, `Secret Service`)
/// makes the refusal actionable: the caller knows what has to be wired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeychainNotWired {
    pub api: &'static str,
}

impl KeychainNotWired {
    pub const fn new(api: &'static str) -> Self {
        Self { api }
    }
}

impl TokenStore for KeychainNotWired {
    fn store(&self, _provider: &str, _account: &str, _tokens: &TokenPair) -> Result<(), NetRefusal> {
        Err(NetRefusal::KeychainNotWired { api: self.api })
    }

    fn load(&self, _provider: &str, _account: &str) -> Result<Option<TokenPair>, NetRefusal> {
        Err(NetRefusal::KeychainNotWired { api: self.api })
    }

    fn forget(&self, _provider: &str, _account: &str) -> Result<(), NetRefusal> {
        Err(NetRefusal::KeychainNotWired { api: self.api })
    }
}

/// The opt-in keychain backend. Exists only with the `os-keychain` feature.
///
/// Token material crosses the process boundary on **stdin**, never in an
/// argument list. The stored record is three percent-encoded lines — access,
/// refresh, expiry — so no serde dependency is needed and a token containing a
/// delimiter cannot split the record. A backend that is absent is named in the
/// refusal; the default build links none of this code.
///
/// [VERIFY] `Windows.Security.Credentials.PasswordVault` from PowerShell and
/// `secret-tool store|lookup|clear` are the interfaces this file was written
/// against. Nothing here has been compiled or run; a mismatch stays inside
/// this module. macOS Keychain remains named but unwired because its command
/// line tool cannot read a secret back without an interactive prompt.
#[cfg(feature = "os-keychain")]
#[derive(Debug, Clone, Copy, Default)]
pub struct OsKeychain;

#[cfg(all(feature = "os-keychain", target_os = "windows"))]
const OS_KEYCHAIN_API: &str = "Credential Manager";
#[cfg(all(feature = "os-keychain", target_os = "macos"))]
const OS_KEYCHAIN_API: &str = "Keychain";
#[cfg(all(feature = "os-keychain", unix, not(target_os = "macos")))]
const OS_KEYCHAIN_API: &str = "Secret Service";
#[cfg(all(
    feature = "os-keychain",
    not(any(target_os = "windows", target_os = "macos", unix))
))]
const OS_KEYCHAIN_API: &str = "none";

#[cfg(feature = "os-keychain")]
fn encode(tokens: &TokenPair) -> String {
    let refresh = tokens
        .refresh
        .as_ref()
        .map(|token| crate::pkce::percent_encode(token.expose()))
        .unwrap_or_default();
    format!(
        "access={}\nrefresh={}\nexpires={}\n",
        crate::pkce::percent_encode(tokens.access.expose()),
        refresh,
        tokens.expires_in_secs.unwrap_or(0)
    )
}

#[cfg(feature = "os-keychain")]
fn decode(text: &str) -> Result<Option<TokenPair>, NetRefusal> {
    let mut access = None;
    let mut refresh = None;
    let mut expires = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "access" => access = Some(crate::provider::percent_decode(value)),
            "refresh" if !value.is_empty() => {
                refresh = Some(crate::token::RefreshToken::new(
                    crate::provider::percent_decode(value),
                ));
            }
            "expires" => {
                let seconds = value.parse::<u64>().unwrap_or(0);
                expires = (seconds > 0).then_some(seconds);
            }
            _ => {}
        }
    }
    match access {
        Some(access) => Ok(Some(TokenPair {
            access: crate::token::AccessToken::new(access),
            refresh,
            expires_in_secs: expires,
        })),
        None => Err(crate::provider::keychain_failed(
            OS_KEYCHAIN_API,
            "the stored token record had no access token",
        )),
    }
}

#[cfg(feature = "os-keychain")]
fn invoke(
    program: &str,
    args: &[&str],
    input: Option<&str>,
) -> Result<std::process::Output, NetRefusal> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut child = Command::new(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            crate::provider::keychain_failed(
                OS_KEYCHAIN_API,
                format!("{program} could not be started: {error}"),
            )
        })?;
    if let Some(text) = input {
        let mut stdin = child.stdin.take().expect("stdin was piped");
        stdin.write_all(text.as_bytes()).map_err(|error| {
            crate::provider::keychain_failed(
                OS_KEYCHAIN_API,
                format!("the token record could not be sent to {program}: {error}"),
            )
        })?;
    }
    child.wait_with_output().map_err(|error| {
        crate::provider::keychain_failed(
            OS_KEYCHAIN_API,
            format!("{program} stopped: {error}"),
        )
    })
}

#[cfg(feature = "os-keychain")]
fn failure(output: &std::process::Output) -> NetRefusal {
    let text = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let text = if text.is_empty() {
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    } else {
        text
    };
    let first = text.lines().next().unwrap_or(&text).trim();
    crate::provider::keychain_failed(
        OS_KEYCHAIN_API,
        first.chars().take(180).collect::<String>(),
    )
}

#[cfg(feature = "os-keychain")]
impl TokenStore for OsKeychain {
    fn store(&self, provider: &str, account: &str, tokens: &TokenPair) -> Result<(), NetRefusal> {
        let record = encode(tokens);
        #[cfg(target_os = "windows")]
        {
            let script = r#"
$ErrorActionPreference = 'Stop'
$secret = [Console]::In.ReadToEnd().TrimEnd([char]13, [char]10)
$vault = New-Object Windows.Security.Credentials.PasswordVault
$cred = New-Object Windows.Security.Credentials.PasswordCredential($args[0], $args[1], $secret)
$vault.Add($cred)
"#;
            let output = invoke(
                "powershell",
                &["-NoProfile", "-NonInteractive", "-STA", "-Command", script, provider, account],
                Some(&record),
            )?;
            return if output.status.success() {
                Ok(())
            } else {
                Err(failure(&output))
            };
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let output = invoke(
                "secret-tool",
                &["store", "--label=Libellus connector", "service", provider, "account", account],
                Some(&record),
            )?;
            return if output.status.success() {
                Ok(())
            } else {
                Err(failure(&output))
            };
        }
        #[cfg(target_os = "macos")]
        {
            let _ = record;
            return Err(NetRefusal::KeychainNotWired { api: OS_KEYCHAIN_API });
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
        {
            let _ = record;
            return Err(NetRefusal::KeychainNotWired { api: OS_KEYCHAIN_API });
        }
    }

    fn load(&self, provider: &str, account: &str) -> Result<Option<TokenPair>, NetRefusal> {
        #[cfg(target_os = "windows")]
        {
            let script = r#"
$ErrorActionPreference = 'Stop'
try {
  $vault = New-Object Windows.Security.Credentials.PasswordVault
  $cred = $vault.Retrieve($args[0], $args[1])
  $cred.RetrievePassword()
  Write-Output $cred.Password
} catch { exit 4 }
"#;
            let output = invoke(
                "powershell",
                &["-NoProfile", "-NonInteractive", "-STA", "-Command", script, provider, account],
                None,
            )?;
            if output.status.code() == Some(4) {
                return Ok(None);
            }
            if !output.status.success() {
                return Err(failure(&output));
            }
            return decode(String::from_utf8_lossy(&output.stdout).trim());
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let output = invoke(
                "secret-tool",
                &["lookup", "service", provider, "account", account],
                None,
            )?;
            if output.status.code() == Some(1) {
                return Ok(None);
            }
            if !output.status.success() {
                return Err(failure(&output));
            }
            return decode(String::from_utf8_lossy(&output.stdout).trim());
        }
        #[cfg(target_os = "macos")]
        {
            return Err(NetRefusal::KeychainNotWired { api: OS_KEYCHAIN_API });
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
        {
            return Err(NetRefusal::KeychainNotWired { api: OS_KEYCHAIN_API });
        }
    }

    fn forget(&self, provider: &str, account: &str) -> Result<(), NetRefusal> {
        #[cfg(target_os = "windows")]
        {
            let script = r#"
$ErrorActionPreference = 'Stop'
try {
  $vault = New-Object Windows.Security.Credentials.PasswordVault
  $cred = New-Object Windows.Security.Credentials.PasswordCredential($args[0], $args[1], '')
  $vault.Delete($cred)
} catch { exit 4 }
"#;
            let output = invoke(
                "powershell",
                &["-NoProfile", "-NonInteractive", "-STA", "-Command", script, provider, account],
                None,
            )?;
            return if output.status.success() || output.status.code() == Some(4) {
                Ok(())
            } else {
                Err(failure(&output))
            };
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let output = invoke(
                "secret-tool",
                &["clear", "service", provider, "account", account],
                None,
            )?;
            return if output.status.success() || output.status.code() == Some(1) {
                Ok(())
            } else {
                Err(failure(&output))
            };
        }
        #[cfg(target_os = "macos")]
        {
            return Err(NetRefusal::KeychainNotWired { api: OS_KEYCHAIN_API });
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
        {
            return Err(NetRefusal::KeychainNotWired { api: OS_KEYCHAIN_API });
        }
    }
}

/// The backend name reported by an OS keychain build.
pub fn os_keychain_api() -> &'static str {
    #[cfg(feature = "os-keychain")]
    {
        OS_KEYCHAIN_API
    }
    #[cfg(not(feature = "os-keychain"))]
    {
        "none"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::AccessToken;

    fn pair(secret: &str) -> TokenPair {
        TokenPair {
            access: AccessToken::new(secret),
            refresh: None,
            expires_in_secs: None,
        }
    }

    #[test]
    fn the_memory_store_round_trips_and_forgets() {
        let store = MemoryTokenStore::new();
        store.store("google_drive", "a@b.c", &pair("t1")).expect("store");
        assert_eq!(store.load("google_drive", "a@b.c").expect("load").expect("some").access.expose(), "t1");
        store.forget("google_drive", "a@b.c").expect("forget");
        assert!(store.load("google_drive", "a@b.c").expect("load").is_none());
    }

    #[test]
    fn the_unwired_keychain_names_its_backend() {
        let store = KeychainNotWired::new("Keychain");
        let refusal = store.store("box", "a", &pair("t")).expect_err("refused");
        assert_eq!(refusal.code(), "keychain_not_wired");
        assert!(refusal.message().contains("Keychain"));
    }
}
