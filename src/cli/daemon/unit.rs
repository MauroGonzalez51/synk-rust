use std::path::{self, Path, PathBuf};

use anyhow::{Context, Result};

// Embedded so the binary can print it. `{exec}` is replaced with the binary path.
const TEMPLATE: &str = include_str!("synk.service");

pub(super) fn print(exec: Option<PathBuf>) -> Result<()> {
    let exec = match exec {
        Some(exec) => exec,
        None => std::env::current_exe().context("resolve running executable")?,
    };
    print!("{}", render(&exec)?);
    Ok(())
}

fn render(exec: &Path) -> Result<String> {
    let exec = path::absolute(exec)?;
    Ok(TEMPLATE.replace("{exec}", &exec_arg(&exec)?))
}

// systemd expands `%` and `$` and splits on spaces: quote and escape when needed.
fn exec_arg(path: &Path) -> Result<String> {
    let path = path
        .to_str()
        .context("executable path is not valid UTF-8")?;
    let plain = path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c));
    if plain {
        return Ok(path.to_string());
    }
    let escaped = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    Ok(format!("\"{escaped}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_path_goes_in_unquoted() -> Result<()> {
        let unit = render(Path::new("/home/me/.local/bin/synk"))?;
        assert!(unit.contains("ExecStart=/home/me/.local/bin/synk daemon\n"));
        Ok(())
    }

    #[test]
    fn template_has_the_three_sections_and_no_placeholder_left() -> Result<()> {
        let unit = render(Path::new("/x/synk"))?;
        for section in ["[Unit]", "[Service]", "[Install]"] {
            assert!(unit.contains(section), "missing {section}");
        }
        assert!(!unit.contains("{exec}"));
        Ok(())
    }

    #[test]
    fn spaces_are_quoted() -> Result<()> {
        assert_eq!(exec_arg(Path::new("/my apps/synk"))?, "\"/my apps/synk\"");
        Ok(())
    }

    #[test]
    fn specifiers_and_quotes_are_escaped() -> Result<()> {
        assert_eq!(exec_arg(Path::new("/a%h/b"))?, "\"/a%%h/b\"");
        assert_eq!(exec_arg(Path::new("/a$b"))?, "\"/a$$b\"");
        assert_eq!(exec_arg(Path::new("/a\"b"))?, "\"/a\\\"b\"");
        assert_eq!(exec_arg(Path::new("/a\\b"))?, "\"/a\\\\b\"");
        Ok(())
    }

    #[test]
    fn relative_exec_becomes_absolute() -> Result<()> {
        let unit = render(Path::new("target/release/synk"))?;
        let line = unit
            .lines()
            .find(|l| l.starts_with("ExecStart="))
            .context("no ExecStart")?;
        assert!(line.starts_with("ExecStart=/"));
        Ok(())
    }

    #[test]
    fn non_utf8_path_is_an_error() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        assert!(exec_arg(Path::new(OsStr::from_bytes(b"/a/\xff"))).is_err());
    }
}
