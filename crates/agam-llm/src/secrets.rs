use std::sync::Arc;

/// Callback invoked by cloud LLM backends to look up API keys dynamically without
/// persisting secrets in config files or logging them.
pub type ApiKeyProvider = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub const KEYRING_SERVICE: &str = "agam";

/// Resolves an API key for `account` checking, in order:
/// 1. Explicit caller-supplied provider callback
/// 2. Environment variables in `env_vars`
/// 3. OS keyring entry under service `"agam"` and account `account`
///
/// Returned secrets must never be logged or included in error messages.
pub fn resolve_api_key(
    provider: Option<&ApiKeyProvider>,
    account: &str,
    env_vars: &[&str],
) -> Option<String> {
    if let Some(cb) = provider
        && let Some(val) = cb(account)
        && !val.trim().is_empty()
    {
        return Some(val);
    }

    for var in env_vars {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return Some(val);
        }
    }

    keyring_lookup(account)
}

fn keyring_lookup(account: &str) -> Option<String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, account).ok()?;
    let secret = entry.get_password().ok()?;
    if secret.trim().is_empty() {
        None
    } else {
        Some(secret)
    }
}
