use std::time::Duration;

use super::{
    Deserialize, FixedBytes, MAX_INTERVAL_SECS, Serialize, Url, is_valid_ipns_name,
    parse_fixed_hex_32, validate_optional_range, validate_range, validate_url_scheme,
};

pub const DEFAULT_INDEXED_ARTIFACT_CONCURRENCY: usize = 6;
pub const DEFAULT_INDEXED_ARTIFACT_MAX_IN_FLIGHT_BYTES: u64 = 64 * 1024 * 1024;
pub const OFFICIAL_INDEXED_ARTIFACT_PUBLISHER_PUBKEY: &str =
    "0x053fc2967addee3cec8d637f6de25401a170faaf16e42585952cb1c50abd85fe";
pub const OFFICIAL_INDEXED_ARTIFACT_IPNS_NAME: &str =
    "k51qzi5uqu5dgbarnyr67fxkcmuyb5aumtsi2p86acs8fxpg3q3r0947ne9726";
pub const OFFICIAL_AMOUNT_STATISTICS_IPNS_NAME: &str =
    "k51qzi5uqu5di2q52bhxc670mbew0ahf7ip06bh02flwcdpyuh9bv0xs9twarb";
pub const OFFICIAL_SITE_LISTS_IPNS_NAME: &str =
    "k51qzi5uqu5dj0ro30z9jwvsluih9xat9e6qm40d2mhajpeawux0my14zy9ydd";
/// Frozen released-settings compatibility data; runtime defaults use the POI gateway list.
pub const OFFICIAL_INDEXED_ARTIFACT_GATEWAYS: &[&str] = &[
    "https://ipfs.io",
    "https://dweb.link",
    "https://ipfs.filebase.io",
];

const MAX_INDEXED_ARTIFACT_CONCURRENCY: u64 = 32;
const MAX_INDEXED_ARTIFACT_IN_FLIGHT_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum IndexedArtifactSourceModeSetting {
    #[default]
    Disabled,
    Official,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct IndexedArtifactSettings {
    pub source_mode: IndexedArtifactSourceModeSetting,
    pub publisher_pubkey: Option<String>,
    pub manifest_source: Option<IndexedArtifactManifestSourceSetting>,
    /// Frozen legacy gateway list retained for released-settings compatibility.
    /// Do not extend this field; runtime indexed-artifact requests use `poi.artifact.gateway_urls`.
    pub gateway_urls: Vec<String>,
    pub max_manifest_age_secs: Option<u64>,
    pub concurrency: Option<usize>,
    pub max_in_flight_bytes: Option<u64>,
    /// Used only by a custom source; empty means no amount statistics are fetched. Written only
    /// when set, because released versions reject unknown fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_statistics_ipns_name: Option<String>,
    /// Used only by a custom source; empty means no site lists are fetched. Written only when
    /// set, because released versions reject unknown fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_lists_ipns_name: Option<String>,
}

impl Default for IndexedArtifactSettings {
    fn default() -> Self {
        Self::official_preset()
    }
}

impl IndexedArtifactSettings {
    #[must_use]
    pub fn official_preset() -> Self {
        Self {
            source_mode: IndexedArtifactSourceModeSetting::Official,
            publisher_pubkey: Some(OFFICIAL_INDEXED_ARTIFACT_PUBLISHER_PUBKEY.to_string()),
            manifest_source: Some(IndexedArtifactManifestSourceSetting::IpnsName(
                OFFICIAL_INDEXED_ARTIFACT_IPNS_NAME.to_string(),
            )),
            gateway_urls: OFFICIAL_INDEXED_ARTIFACT_GATEWAYS
                .iter()
                .map(ToString::to_string)
                .collect(),
            max_manifest_age_secs: None,
            concurrency: None,
            max_in_flight_bytes: None,
            amount_statistics_ipns_name: None,
            site_lists_ipns_name: None,
        }
    }

    #[must_use]
    pub fn disabled_preset() -> Self {
        Self {
            source_mode: IndexedArtifactSourceModeSetting::Disabled,
            publisher_pubkey: Some(OFFICIAL_INDEXED_ARTIFACT_PUBLISHER_PUBKEY.to_string()),
            manifest_source: Some(IndexedArtifactManifestSourceSetting::IpnsName(
                OFFICIAL_INDEXED_ARTIFACT_IPNS_NAME.to_string(),
            )),
            gateway_urls: OFFICIAL_INDEXED_ARTIFACT_GATEWAYS
                .iter()
                .map(ToString::to_string)
                .collect(),
            max_manifest_age_secs: None,
            concurrency: None,
            max_in_flight_bytes: None,
            amount_statistics_ipns_name: None,
            site_lists_ipns_name: None,
        }
    }

    /// The amount-statistics IPNS name of the selected source, or `None` when it fetches no
    /// amount statistics.
    #[must_use]
    pub fn effective_amount_statistics_ipns_name(&self) -> Option<&str> {
        match self.source_mode {
            IndexedArtifactSourceModeSetting::Disabled => None,
            IndexedArtifactSourceModeSetting::Official => {
                Some(OFFICIAL_AMOUNT_STATISTICS_IPNS_NAME)
            }
            IndexedArtifactSourceModeSetting::Custom => self
                .amount_statistics_ipns_name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty()),
        }
    }

    /// The site-lists IPNS name of the selected source, or `None` when it fetches no site lists.
    #[must_use]
    pub fn effective_site_lists_ipns_name(&self) -> Option<&str> {
        match self.source_mode {
            IndexedArtifactSourceModeSetting::Disabled => None,
            IndexedArtifactSourceModeSetting::Official => Some(OFFICIAL_SITE_LISTS_IPNS_NAME),
            IndexedArtifactSourceModeSetting::Custom => self
                .site_lists_ipns_name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty()),
        }
    }

    pub(super) fn source_config(
        &self,
        gateway_urls: &[String],
    ) -> Option<IndexedArtifactSourceConfig> {
        match self.source_mode {
            IndexedArtifactSourceModeSetting::Disabled => None,
            IndexedArtifactSourceModeSetting::Official => {
                Some(Self::official_source_config(gateway_urls))
            }
            IndexedArtifactSourceModeSetting::Custom => {
                Some(self.custom_source_config(gateway_urls))
            }
        }
    }

    fn official_source_config(gateway_urls: &[String]) -> IndexedArtifactSourceConfig {
        IndexedArtifactSourceConfig {
            trusted_publisher_pubkey: parse_fixed_hex_32(
                OFFICIAL_INDEXED_ARTIFACT_PUBLISHER_PUBKEY,
            )
            .expect("official indexed artifact publisher public key is valid"),
            manifest_source: IndexedArtifactManifestSource::IpnsName(
                OFFICIAL_INDEXED_ARTIFACT_IPNS_NAME.to_string(),
            ),
            gateway_urls: gateway_urls
                .iter()
                .map(|gateway| Url::parse(gateway).expect("validated indexed artifact gateway URL"))
                .collect(),
            max_manifest_age: None,
            concurrency: DEFAULT_INDEXED_ARTIFACT_CONCURRENCY,
            max_in_flight_bytes: DEFAULT_INDEXED_ARTIFACT_MAX_IN_FLIGHT_BYTES,
            amount_statistics_ipns_name: Some(OFFICIAL_AMOUNT_STATISTICS_IPNS_NAME.to_string()),
        }
    }

    fn custom_source_config(&self, gateway_urls: &[String]) -> IndexedArtifactSourceConfig {
        IndexedArtifactSourceConfig {
            trusted_publisher_pubkey: parse_fixed_hex_32(
                self.publisher_pubkey
                    .as_deref()
                    .expect("validated indexed artifact publisher public key"),
            )
            .expect("validated indexed artifact publisher public key"),
            manifest_source: self
                .manifest_source
                .as_ref()
                .expect("validated indexed artifact manifest source")
                .to_runtime(),
            gateway_urls: gateway_urls
                .iter()
                .map(|gateway| Url::parse(gateway).expect("validated indexed artifact gateway URL"))
                .collect(),
            max_manifest_age: self.max_manifest_age_secs.map(Duration::from_secs),
            concurrency: self
                .concurrency
                .unwrap_or(DEFAULT_INDEXED_ARTIFACT_CONCURRENCY),
            max_in_flight_bytes: self
                .max_in_flight_bytes
                .unwrap_or(DEFAULT_INDEXED_ARTIFACT_MAX_IN_FLIGHT_BYTES),
            amount_statistics_ipns_name: self
                .effective_amount_statistics_ipns_name()
                .map(ToString::to_string),
        }
    }

    pub(super) fn validate(&self, errors: &mut Vec<String>) {
        if matches!(self.source_mode, IndexedArtifactSourceModeSetting::Custom) {
            self.validate_custom_source(errors);
        }
    }

    fn validate_custom_source(&self, errors: &mut Vec<String>) {
        self.validate_required_source(errors);
        validate_optional_range(
            "indexed_artifacts.max_manifest_age_secs",
            self.max_manifest_age_secs,
            1,
            MAX_INTERVAL_SECS * 365,
            errors,
        );
        validate_optional_usize_range(
            "indexed_artifacts.concurrency",
            self.concurrency,
            1,
            MAX_INDEXED_ARTIFACT_CONCURRENCY,
            errors,
        );
        validate_optional_range(
            "indexed_artifacts.max_in_flight_bytes",
            self.max_in_flight_bytes,
            1,
            MAX_INDEXED_ARTIFACT_IN_FLIGHT_BYTES,
            errors,
        );
        if self
            .effective_amount_statistics_ipns_name()
            .is_some_and(|name| !is_valid_ipns_name(name))
        {
            errors.push(
                "indexed_artifacts.amount_statistics_ipns_name must be a valid IPNS name"
                    .to_string(),
            );
        }
        // CID parsing drops everything through `/ipfs/`; the name is sent as one path segment.
        if self
            .effective_site_lists_ipns_name()
            .is_some_and(|name| name.contains('/') || !is_valid_ipns_name(name))
        {
            errors.push(
                "indexed_artifacts.site_lists_ipns_name must be a valid IPNS name".to_string(),
            );
        }
    }

    fn validate_required_source(&self, errors: &mut Vec<String>) {
        match self.publisher_pubkey.as_deref() {
            Some(pubkey) if pubkey.trim().is_empty() => {
                errors.push("indexed_artifacts.publisher_pubkey is required".to_string());
            }
            Some(pubkey) if parse_fixed_hex_32(pubkey).is_err() => errors
                .push("indexed_artifacts.publisher_pubkey must be a 32-byte hex value".to_string()),
            Some(_) => {}
            None => errors.push("indexed_artifacts.publisher_pubkey is required".to_string()),
        }
        match &self.manifest_source {
            Some(source) => source.validate("indexed_artifacts.manifest_source", errors),
            None => errors.push("indexed_artifacts.manifest_source is required".to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum IndexedArtifactManifestSourceSetting {
    Url(String),
    Cid(String),
    IpnsName(String),
}

impl IndexedArtifactManifestSourceSetting {
    pub(super) fn validate(&self, field: &str, errors: &mut Vec<String>) {
        match self {
            Self::Url(url) => validate_url_scheme(field, url, &["http", "https"], errors),
            Self::Cid(cid) | Self::IpnsName(cid) => {
                if cid.trim().is_empty() {
                    errors.push(format!("{field} must not be empty"));
                }
            }
        }
    }

    pub(super) fn to_runtime(&self) -> IndexedArtifactManifestSource {
        match self {
            Self::Url(url) => IndexedArtifactManifestSource::Url(
                Url::parse(url).expect("validated indexed artifact manifest URL"),
            ),
            Self::Cid(cid) => IndexedArtifactManifestSource::Cid(cid.trim().to_string()),
            Self::IpnsName(name) => {
                IndexedArtifactManifestSource::IpnsName(name.trim().to_string())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexedArtifactManifestSource {
    Url(Url),
    Cid(String),
    IpnsName(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedArtifactSourceConfig {
    pub trusted_publisher_pubkey: FixedBytes<32>,
    pub manifest_source: IndexedArtifactManifestSource,
    pub gateway_urls: Vec<Url>,
    pub max_manifest_age: Option<Duration>,
    pub concurrency: usize,
    pub max_in_flight_bytes: u64,
    pub amount_statistics_ipns_name: Option<String>,
}

fn validate_optional_usize_range(
    field: &str,
    value: Option<usize>,
    min: u64,
    max: u64,
    errors: &mut Vec<String>,
) {
    if let Some(value) = value {
        validate_range(field, value as u64, min, max, errors);
    }
}
