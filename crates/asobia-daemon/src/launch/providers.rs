//! Which provider launches a copy: the registry, looked up by the copy's provider id (as
//! the store keeps it with the copy).
//!
//! Adding a provider is one line where the daemon builds the registry (`serve.rs`):
//! another entry in the list it hands to [`Providers::new`].

use std::sync::Arc;

use asobia_api::{LibraryProvider, ProviderId};

/// The providers whose games the daemon launches.
#[derive(Clone)]
pub struct Providers {
    list: Vec<(ProviderId, Arc<dyn LibraryProvider>)>,
}

impl Providers {
    /// Each provider under its own id (`descriptor().id`). A second provider with the
    /// same id is never asked: the first one stays.
    pub fn new(list: Vec<Arc<dyn LibraryProvider>>) -> Self {
        let mut by_id: Vec<(ProviderId, Arc<dyn LibraryProvider>)> = Vec::new();
        for provider in list {
            let id = provider.descriptor().id;
            if !by_id.iter().any(|(known, _)| known == &id) {
                by_id.push((id, provider));
            }
        }
        Self { list: by_id }
    }

    /// The provider of a copy, if the daemon launches its games.
    pub fn get(&self, id: &ProviderId) -> Option<Arc<dyn LibraryProvider>> {
        self.list
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, provider)| Arc::clone(provider))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_provider_steam::{STEAM_PROVIDER_ID, SteamConfig, SteamProvider};

    #[test]
    fn a_copy_finds_its_provider_by_id_and_nothing_else() {
        let providers = Providers::new(vec![
            Arc::new(SteamProvider::new(SteamConfig::default())),
            Arc::new(SteamProvider::new(SteamConfig::default())),
        ]);
        let steam = ProviderId(STEAM_PROVIDER_ID.to_owned());
        assert!(providers.get(&steam).is_some());
        assert!(providers.get(&ProviderId("epic".into())).is_none());
        assert_eq!(providers.list.len(), 1, "one entry per id");
    }
}
