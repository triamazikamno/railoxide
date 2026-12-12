//! Which held phishing site lists name a host. Makes no request.

use sync_service::HeldSiteLists;

use crate::display_name::sanitize_display_name;

/// The display names of the providers whose list names `host`, in provider id order. A name that
/// sanitises to nothing shows as the provider id.
#[must_use]
pub fn site_list_provider_names(lists: &HeldSiteLists, host: &str) -> Vec<String> {
    lists
        .providers_listing(host)
        .into_iter()
        .map(|provider| sanitize_display_name(&provider.name).unwrap_or(provider.id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sync_service::{PhishingHostsSnapshot, SiteListProvider};

    fn held(providers: &[(&str, &str, &[&str])]) -> HeldSiteLists {
        HeldSiteLists::new(providers.iter().map(|(id, name, blocked)| {
            (
                SiteListProvider {
                    id: (*id).to_owned(),
                    name: (*name).to_owned(),
                },
                PhishingHostsSnapshot {
                    encoding_version: 1,
                    blocked: blocked.iter().map(|host| (*host).to_owned()).collect(),
                    allowed: Vec::new(),
                },
            )
        }))
    }

    #[test]
    fn names_the_providers_that_list_a_host() {
        let lists = held(&[
            ("scamsniffer", "ScamSniffer", &["evil.example"]),
            ("metamask", "MetaMask", &["evil.example", "other.example"]),
        ]);

        assert_eq!(
            site_list_provider_names(&lists, "evil.example"),
            ["MetaMask", "ScamSniffer"]
        );
        assert_eq!(
            site_list_provider_names(&lists, "other.example"),
            ["MetaMask"]
        );
        assert_eq!(
            site_list_provider_names(&lists, "fine.example"),
            [] as [String; 0]
        );
        assert_eq!(
            site_list_provider_names(&HeldSiteLists::default(), "evil.example"),
            [] as [String; 0]
        );
    }

    #[test]
    fn provider_names_are_sanitised_and_fall_back_to_the_id() {
        let lists = held(&[
            ("metamask", "\u{202e}MetaMask\u{202c}", &["evil.example"]),
            ("blank", " \u{2066}\t ", &["evil.example"]),
        ]);

        assert_eq!(
            site_list_provider_names(&lists, "evil.example"),
            ["blank", "MetaMask"]
        );
    }
}
