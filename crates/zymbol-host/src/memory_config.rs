//! Who decides how much memory a program may take (D-35,
//! `zymbol-design/MEMORY_LIMITS.md` M-4): defaults, the administrator's file,
//! then the user's file, the environment and `--max-memory` — and when the
//! administrator wrote a file, everything after it may only tighten.
//!
//! Tighter means a larger reserve, a smaller `max`, the swap not counted. A
//! looser value under an administrator's file is ignored, not refused. A file
//! that cannot be read as M-4 says stops `zymbol` before anything runs: a limit
//! nobody can read is not a limit.

use std::path::{Path, PathBuf};

use zymbol_common::memory::{parse_reserve, parse_size, Policy};

/// One layer's values, as written; `None` = this layer does not say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layer {
    pub reserve: Option<String>,
    pub reserve_min: Option<String>,
    pub swap: Option<bool>,
    pub max: Option<String>,
}

impl Layer {
    /// The built-in values: reserve = max(256 MiB, 10 % of the RAM), no swap,
    /// no `max`.
    pub fn defaults() -> Layer {
        Layer {
            reserve: Some("10%".into()),
            reserve_min: Some("256MiB".into()),
            swap: Some(false),
            max: None,
        }
    }

    /// `other`'s values where it has them, ours elsewhere.
    fn overlay(&self, other: &Layer) -> Layer {
        Layer {
            reserve: other.reserve.clone().or_else(|| self.reserve.clone()),
            reserve_min: other.reserve_min.clone().or_else(|| self.reserve_min.clone()),
            swap: other.swap.or(self.swap),
            max: other.max.clone().or_else(|| self.max.clone()),
        }
    }

    /// The numbers, in bytes, for a machine with `ram` bytes of RAM. `from`
    /// names where a bad value came from.
    fn policy(&self, ram: u64, from: &str) -> Result<Policy, String> {
        let bad = |key: &str, e: String| format!("{}: memory.{}: {}", from, key, e);
        let reserve = match &self.reserve {
            Some(t) => parse_reserve(t, ram).map_err(|e| bad("reserve", e))?,
            None => 0,
        };
        let reserve_min = match &self.reserve_min {
            Some(t) => parse_size(t).map_err(|e| bad("reserve_min", e))?,
            None => 0,
        };
        let max = match &self.max {
            Some(t) => {
                let m = parse_size(t).map_err(|e| bad("max", e))?;
                if m == 0 {
                    return Err(bad("max", "0 would let no program run; leave it out for no limit".into()));
                }
                Some(m)
            }
            None => None,
        };
        Ok(Policy { reserve: reserve.max(reserve_min), swap: self.swap.unwrap_or(false), max })
    }
}

/// The stricter of two policies, field by field.
fn tighten(floor: Policy, wanted: Policy) -> Policy {
    Policy {
        reserve: floor.reserve.max(wanted.reserve),
        swap: floor.swap && wanted.swap,
        max: match (floor.max, wanted.max) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        },
    }
}

/// The administrator's file.
pub fn system_file() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        base.join("Zymbol").join("zymbol.toml")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/etc/zymbol/zymbol.toml")
    }
}

/// The user's file, if there is a home to put it in.
pub fn user_file() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Zymbol").join("zymbol.toml"))
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("zymbol").join("zymbol.toml"))
    }
}

/// A configuration file's `[memory]` table; `Ok(None)` when there is no file.
pub fn read_file(path: &Path) -> Result<Option<Layer>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {}", path.display(), e)),
    };
    parse_file(&text).map(Some).map_err(|e| format!("{}: {}", path.display(), e))
}

/// The `[memory]` table of a configuration file's text.
pub fn parse_file(text: &str) -> Result<Layer, String> {
    let doc: toml::Table = text.parse().map_err(|e: toml::de::Error| e.message().to_string())?;
    let mut layer = Layer::default();
    for (section, value) in &doc {
        if section != "memory" {
            return Err(format!("unknown table [{}]: the only one is [memory]", section));
        }
        let Some(table) = value.as_table() else {
            return Err("memory must be a table: write [memory]".into());
        };
        for (key, v) in table {
            let size = |v: &toml::Value| match v {
                toml::Value::String(s) => Ok(s.clone()),
                toml::Value::Integer(n) if *n >= 0 => Ok(n.to_string()),
                _ => Err(format!("memory.{}: write a size as a string, as \"800MiB\"", key)),
            };
            match key.as_str() {
                "reserve" => layer.reserve = Some(size(v)?),
                "reserve_min" => layer.reserve_min = Some(size(v)?),
                "max" => layer.max = Some(size(v)?),
                "swap" => {
                    layer.swap = Some(v.as_bool().ok_or("memory.swap: write true or false")?)
                }
                other => {
                    return Err(format!(
                        "unknown key memory.{}: the keys are reserve, reserve_min, swap and max",
                        other))
                }
            }
        }
    }
    Ok(layer)
}

/// `ZYMBOL_MEMORY_RESERVE`, `_RESERVE_MIN`, `_SWAP`, `_MAX`.
pub fn env_layer(get: impl Fn(&str) -> Option<String>) -> Result<Layer, String> {
    let swap = match get("ZYMBOL_MEMORY_SWAP").as_deref().map(str::trim) {
        None | Some("") => None,
        Some("true") | Some("1") => Some(true),
        Some("false") | Some("0") => Some(false),
        Some(other) => {
            return Err(format!("ZYMBOL_MEMORY_SWAP: '{}' is not true or false", other));
        }
    };
    let nonempty = |k: &str| get(k).filter(|v| !v.trim().is_empty());
    Ok(Layer {
        reserve: nonempty("ZYMBOL_MEMORY_RESERVE"),
        reserve_min: nonempty("ZYMBOL_MEMORY_RESERVE_MIN"),
        swap,
        max: nonempty("ZYMBOL_MEMORY_MAX"),
    })
}

/// The policy in force, from every layer. `ram`: the machine's RAM, for a
/// reserve written as a percentage.
pub fn resolve(
    ram: u64,
    admin: Option<Layer>,
    user: Option<Layer>,
    env: Layer,
    cli_max: Option<String>,
) -> Result<Policy, String> {
    let cli = Layer { max: cli_max, ..Layer::default() };
    let admin_layer = admin.as_ref().map(|a| Layer::defaults().overlay(a));
    let base = admin_layer.clone().unwrap_or_else(Layer::defaults);
    let wanted = base
        .overlay(user.as_ref().unwrap_or(&Layer::default()))
        .overlay(&env)
        .overlay(&cli)
        .policy(ram, "the user's configuration (their file, ZYMBOL_MEMORY_*, --max-memory)")?;
    match admin_layer {
        Some(a) => Ok(tighten(a.policy(ram, "the administrator's configuration")?, wanted)),
        None => Ok(wanted),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * MIB;

    fn layer(text: &str) -> Layer {
        parse_file(text).unwrap()
    }

    #[test]
    fn the_defaults_are_ten_percent_and_never_under_256_mib() {
        let p = resolve(8 * GIB, None, None, Layer::default(), None).unwrap();
        assert_eq!(p, Policy { reserve: 8 * GIB / 10, swap: false, max: None });
        let small = resolve(GIB, None, None, Layer::default(), None).unwrap();
        assert_eq!(small.reserve, 256 * MIB);
    }

    #[test]
    fn without_an_administrator_the_user_decides() {
        let user = layer("[memory]\nreserve = \"64MiB\"\nreserve_min = \"0\"\nswap = true\n");
        let p = resolve(8 * GIB, None, Some(user), Layer::default(), None).unwrap();
        assert_eq!(p, Policy { reserve: 64 * MIB, swap: true, max: None });
    }

    #[test]
    fn under_an_administrator_the_user_only_tightens() {
        let admin = layer("[memory]\nreserve = \"1GiB\"\nswap = true\nmax = \"4GiB\"\n");
        let looser = layer("[memory]\nreserve = \"64MiB\"\nreserve_min = \"0\"\nmax = \"8GiB\"\n");
        let p = resolve(8 * GIB, Some(admin.clone()), Some(looser), Layer::default(), None).unwrap();
        assert_eq!(p, Policy { reserve: GIB, swap: true, max: Some(4 * GIB) });

        let tighter = layer("[memory]\nreserve = \"2GiB\"\nswap = false\n");
        let p = resolve(8 * GIB, Some(admin), Some(tighter), Layer::default(), Some("1GiB".into())).unwrap();
        assert_eq!(p, Policy { reserve: 2 * GIB, swap: false, max: Some(GIB) });
    }

    #[test]
    fn the_environment_and_the_flag_come_last() {
        let env = env_layer(|k| match k {
            "ZYMBOL_MEMORY_MAX" => Some("2GiB".into()),
            "ZYMBOL_MEMORY_SWAP" => Some("1".into()),
            _ => None,
        })
        .unwrap();
        let p = resolve(8 * GIB, None, None, env.clone(), None).unwrap();
        assert_eq!(p.max, Some(2 * GIB));
        assert!(p.swap);
        let p = resolve(8 * GIB, None, None, env, Some("512MiB".into())).unwrap();
        assert_eq!(p.max, Some(512 * MIB));
    }

    #[test]
    fn a_file_nobody_can_read_is_refused() {
        assert!(parse_file("[memoria]\nreserve = \"1GiB\"\n").is_err());
        assert!(parse_file("[memory]\nreserva = \"1GiB\"\n").is_err());
        assert!(parse_file("[memory]\nswap = \"yes\"\n").is_err());
        assert!(parse_file("[memory]\nreserve = 1.5\n").is_err());
        assert!(parse_file("not toml at all [").is_err());
        let bad = layer("[memory]\nmax = \"4GB\"\n");
        assert!(resolve(8 * GIB, None, Some(bad), Layer::default(), None).is_err());
        assert!(env_layer(|k| (k == "ZYMBOL_MEMORY_SWAP").then(|| "maybe".into())).is_err());
        assert!(resolve(8 * GIB, None, None, Layer::default(), Some("0".into())).is_err());
    }

    #[test]
    fn an_empty_file_says_nothing() {
        assert_eq!(layer(""), Layer::default());
        assert_eq!(layer("[memory]\n"), Layer::default());
    }

    #[test]
    fn a_missing_file_is_no_file() {
        assert_eq!(read_file(Path::new("/nonexistent/zymbol.toml")), Ok(None));
    }
}
