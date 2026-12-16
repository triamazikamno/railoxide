use std::path::PathBuf;

use clap::Parser;
use directories::BaseDirs;

const DEFAULT_DB_PATH: &str = "db";
const APP_DATA_DIR: &str = "RailOxide";

#[derive(Clone, Parser)]
#[command(name = "wallet", version, about = "Railgun wallet desktop GUI.")]
pub(crate) struct Options {
    /// Dedicated profile directory. On Unix it (or a symlink's target) is made private (0700).
    #[arg(long)]
    pub(crate) db_path: Option<PathBuf>,
}

pub(crate) fn default_db_path() -> PathBuf {
    BaseDirs::new().map_or_else(
        || PathBuf::from(DEFAULT_DB_PATH),
        |dirs| dirs.data_local_dir().join(APP_DATA_DIR),
    )
}

impl Options {
    pub(crate) fn from_args() -> Self {
        <Self as Parser>::parse()
    }
}

#[cfg(test)]
mod tests {
    use super::Options;
    use clap::Parser;

    #[test]
    fn accepts_db_path() {
        let options =
            Options::try_parse_from(["wallet", "--db-path", "custom-db"]).expect("parse db path");
        assert_eq!(
            options.db_path.as_deref(),
            Some(std::path::Path::new("custom-db"))
        );
    }

    #[test]
    fn rejects_removed_configuration_flags() {
        for flag in [
            "--network-mode",
            "--proxy",
            "--build-cache",
            "--poi-read-source",
            "--poi-artifact-gateway",
        ] {
            assert!(
                Options::try_parse_from(["wallet", flag, "value"]).is_err(),
                "{flag} should be rejected"
            );
        }
    }
}
