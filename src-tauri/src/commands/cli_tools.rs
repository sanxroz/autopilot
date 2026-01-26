use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

static CLI_TOOL_CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

/// System-wide paths to check for CLI tools
const COMMON_PATHS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/opt/local/bin",
];

/// User-specific paths relative to home directory
const USER_PATHS: &[&str] = &[
    ".local/bin",        // pip, pipx installs
    ".cargo/bin",        // Rust/cargo installs
    ".npm-global/bin",   // npm global installs (custom prefix)
    ".volta/bin",        // Volta (Node version manager)
    ".nvm/current/bin",  // nvm current
    ".bun/bin",          // Bun
    ".deno/bin",         // Deno
    "go/bin",            // Go binaries
    ".local/share/pnpm", // pnpm global
];

/// Get the user's home directory
fn get_home_dir() -> Option<String> {
    // Try HOME env var first (most reliable)
    if let Ok(home) = std::env::var("HOME") {
        return Some(home);
    }

    // Fallback to dirs crate behavior (user's home from passwd)
    #[cfg(unix)]
    {
        if let Some(home) = dirs::home_dir() {
            return home.to_str().map(|s| s.to_string());
        }
    }

    None
}

/// Build list of paths to search including user-specific paths
fn get_search_paths() -> Vec<String> {
    let mut paths: Vec<String> = COMMON_PATHS.iter().map(|s| s.to_string()).collect();

    if let Some(home) = get_home_dir() {
        for user_path in USER_PATHS {
            paths.push(format!("{}/{}", home, user_path));
        }

        // Also check for npm global bin in common locations
        // npm config get prefix typically returns /usr/local or ~/.npm-global
        let npm_paths = [
            format!("{}/.npm/bin", home),
            format!("{}/node_modules/.bin", home),
        ];
        paths.extend(npm_paths);
    }

    paths
}

pub fn find_cli_tool(name: &str) -> Result<String, String> {
    let cache = CLI_TOOL_CACHE.get_or_init(|| Mutex::new(HashMap::new()));

    {
        let cache_guard = cache.lock();
        if let Some(path) = cache_guard.get(name) {
            return Ok(path.clone());
        }
    }

    // 1. Check common system and user paths
    for base_path in get_search_paths() {
        let full_path = format!("{}/{}", base_path, name);
        if Path::new(&full_path).exists() && is_executable(&full_path) {
            cache.lock().insert(name.to_string(), full_path.clone());
            return Ok(full_path);
        }
    }

    // 2. Try basic which command (works in terminal, not in GUI apps usually)
    if let Ok(output) = Command::new("which").arg(name).output() {
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() && Path::new(&path).exists() {
                cache.lock().insert(name.to_string(), path.clone());
                return Ok(path);
            }
        }
    }

    // 3. Try through a login shell (loads user's PATH from shell config)
    if let Some(path) = try_shell_which(name) {
        cache.lock().insert(name.to_string(), path.clone());
        return Ok(path);
    }

    Err(format!(
        "{} CLI not found. Please ensure {} is installed.\n\
         Expected locations:\n\
         - /opt/homebrew/bin/{} (Homebrew on Apple Silicon)\n\
         - /usr/local/bin/{} (Homebrew on Intel)\n\
         - ~/.local/bin/{} (pip/pipx)\n\
         - ~/.cargo/bin/{} (cargo)\n\
         Install with: brew install {} (or appropriate package manager)",
        name, name, name, name, name, name, name
    ))
}

fn is_executable(path: &str) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = std::fs::metadata(path) {
            let permissions = metadata.permissions();
            return permissions.mode() & 0o111 != 0;
        }
    }
    #[cfg(not(unix))]
    {
        return Path::new(path).exists();
    }
    false
}

fn try_shell_which(name: &str) -> Option<String> {
    let shells = ["/bin/zsh", "/bin/bash", "/bin/sh"];

    for shell in shells {
        if !Path::new(shell).exists() {
            continue;
        }

        // Use -l (login) and -i (interactive) to ensure shell config is loaded
        // The -c must come last as it takes the command as its argument
        let result = Command::new(shell)
            .args(["-l", "-i", "-c", &format!("which {}", name)])
            .output();

        if let Ok(output) = result {
            if output.status.success() {
                let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !path.is_empty() && Path::new(&path).exists() {
                    return Some(path);
                }
            }
        }
    }

    None
}

#[allow(dead_code)]
pub fn clear_cache() {
    if let Some(cache) = CLI_TOOL_CACHE.get() {
        cache.lock().clear();
    }
}

#[allow(dead_code)]
pub fn get_cached_path(name: &str) -> Option<String> {
    CLI_TOOL_CACHE
        .get()
        .and_then(|cache| cache.lock().get(name).cloned())
}
