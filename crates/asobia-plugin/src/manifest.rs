//! What the host knows about a plugin before it starts it: who it is,
//! under which license, how it runs and what it was allowed to do.
//!
//! Minimal on purpose. It has the fields the plugin manifest of the
//! architecture plan (`asobia-plugin.toml`, milestone M5) starts with, so a
//! manifest file and a consent screen can fill it later. Today the daemon
//! builds the one of the built-in Steam provider in code.
//!
//! The manifest is the host's word, not the plugin's: the plugin's own
//! descriptor (its answer to `initialize`) must stay inside it, and every
//! host call is checked against [`PluginManifest::permissions`].

use asobia_api::{Capability, Permission, ProviderDescriptor, ProviderId};
use serde::{Deserialize, Serialize};

/// One plugin as the host knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    /// The provider id the plugin answers as (`steam`).
    pub id: String,
    /// A name for people.
    pub name: String,
    pub version: String,
    /// SPDX expression (`MIT OR Apache-2.0`).
    pub license: String,
    pub runtime: Runtime,
    /// What the plugin provides. Only `library` exists today.
    pub provides: Vec<Provides>,
    /// The provider's optional calls the host may make. A call outside
    /// this list is answered `unsupported` without asking the plugin.
    pub capabilities: Vec<Capability>,
    /// What the plugin may ask of the host: granted, not requested.
    pub permissions: Vec<Permission>,
}

/// How the plugin runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Runtime {
    /// Its own program, speaking the protocol over its standard input and
    /// output. `program` is a file name next to the host's own program,
    /// without the system's ending (`.exe` is added on Windows).
    Process { program: String },
}

/// What a plugin provides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provides {
    /// A [`LibraryProvider`](asobia_api::LibraryProvider): games, accounts, launch plans.
    Library,
}

impl PluginManifest {
    /// The descriptor the host shows for the plugin before (and without)
    /// starting it: the manifest's id, capabilities and permissions.
    pub fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: ProviderId(self.id.clone()),
            capabilities: self.capabilities.clone(),
            permissions: self.permissions.clone(),
        }
    }

    /// Why the plugin's own descriptor does not fit this manifest, if it
    /// does not: another id, a capability or a permission the manifest does
    /// not have. A plugin may claim less than its manifest, never more.
    pub fn check(&self, theirs: &ProviderDescriptor) -> Result<(), Mismatch> {
        if theirs.id.0 != self.id {
            return Err(Mismatch::Id);
        }
        if theirs
            .capabilities
            .iter()
            .any(|c| !self.capabilities.contains(c))
        {
            return Err(Mismatch::Capability);
        }
        if theirs
            .permissions
            .iter()
            .any(|p| !self.permissions.contains(p))
        {
            return Err(Mismatch::Permission);
        }
        Ok(())
    }
}

/// How a plugin's descriptor goes beyond its manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Mismatch {
    #[error("the plugin answers with another id")]
    Id,
    #[error("the plugin claims a capability its manifest does not have")]
    Capability,
    #[error("the plugin claims a permission it was not granted")]
    Permission,
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_api::{KnownDir, RegistryHive, RegistryKey};

    fn manifest() -> PluginManifest {
        PluginManifest {
            id: "steam".into(),
            name: "Steam".into(),
            version: "0.1.0".into(),
            license: "MIT OR Apache-2.0".into(),
            runtime: Runtime::Process {
                program: "asobia-plugin-steam".into(),
            },
            provides: vec![Provides::Library],
            capabilities: vec![Capability::Launch, Capability::ChangeStamp],
            permissions: vec![Permission::KnownDirs, Permission::ReadStoreFolders],
        }
    }

    #[test]
    fn a_plugin_may_claim_less_never_more() {
        let m = manifest();
        let mut theirs = m.descriptor();
        assert_eq!(m.check(&theirs), Ok(()));
        theirs.capabilities.pop();
        theirs.permissions.clear();
        assert_eq!(m.check(&theirs), Ok(()));

        let mut other = m.descriptor();
        other.id = ProviderId("epic".into());
        assert_eq!(m.check(&other), Err(Mismatch::Id));
        let mut more = m.descriptor();
        more.capabilities.push(Capability::Playtime);
        assert_eq!(m.check(&more), Err(Mismatch::Capability));
        let mut wider = m.descriptor();
        wider.permissions.push(Permission::ReadRegistry {
            key: RegistryKey {
                hive: RegistryHive::LocalMachine,
                path: r"Software\Other".into(),
                value: "X".into(),
            },
        });
        assert_eq!(m.check(&wider), Err(Mismatch::Permission));
        let mut roots = m.descriptor();
        roots.permissions = vec![Permission::ReadFolders {
            roots: vec![asobia_api::FolderRoot {
                known: KnownDir::Home,
                path: String::new(),
            }],
        }];
        assert_eq!(m.check(&roots), Err(Mismatch::Permission));
    }

    #[test]
    fn the_manifest_reads_like_the_plan_sketches_it() {
        let text = serde_json::to_string(&manifest()).unwrap();
        assert!(text.contains(r#""runtime":{"kind":"process","program":"asobia-plugin-steam"}"#));
        assert!(text.contains(r#""provides":["library"]"#));
        let back: PluginManifest = serde_json::from_str(&text).unwrap();
        assert_eq!(back, manifest());
    }
}
