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
    /// The only hosts the daemon may download this plugin's `remote_assets`
    /// from (`docs/spec/plugins.md`, "Media hosts"): plain DNS names, no
    /// address, port or user part. Empty (and absent in an older manifest):
    /// the plugin has no pictures by address. The host's word, like the
    /// permissions: the plugin cannot widen it. Read it through
    /// [`PluginManifest::media_hosts`], which drops what is not a host name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media_hosts: Vec<String>,
}

/// The most media hosts a manifest may name.
pub const MAX_MEDIA_HOSTS: usize = 8;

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

    /// The hosts the plugin's pictures may be downloaded from, lower case:
    /// the valid entries of `media_hosts` (see [`is_media_host`]), at most
    /// [`MAX_MEDIA_HOSTS`]. An entry that is not a plain host name is left
    /// out, never fixed.
    pub fn media_hosts(&self) -> Vec<String> {
        self.media_hosts
            .iter()
            .filter(|h| is_media_host(h))
            .map(|h| h.to_ascii_lowercase())
            .take(MAX_MEDIA_HOSTS)
            .collect()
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

/// Whether `host` is a plain DNS name a manifest may name as a media host:
/// ASCII letters, digits and hyphens in labels of 1 to 63 characters
/// separated by dots, at least two labels, no label that starts or ends
/// with a hyphen, a last label that does not read as a number (decimal, or `0x`
/// and hex digits: `0x7f.0x1` and `1.0x1` are addresses in disguise), at most 253
/// characters. No port, user part, wildcard or path.
pub fn is_media_host(host: &str) -> bool {
    if host.len() > 253 || !host.is_ascii() {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && !ends_in_a_number(host)
}

/// Whether the last label reads as a number the way the URL standard reads one
/// (decimal digits, or `0x` and hex digits). The same rule as `asobia_net`'s, kept as a
/// small copy: this crate does not depend on the network crate.
fn ends_in_a_number(host: &str) -> bool {
    let last = host.rsplit('.').next().unwrap_or(host).to_ascii_lowercase();
    match last.strip_prefix("0x") {
        Some(hex) => hex.bytes().all(|b| b.is_ascii_hexdigit()),
        None => !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()),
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
            media_hosts: Vec::new(),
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

    #[test]
    fn an_older_manifest_has_no_media_hosts_and_a_new_one_keeps_only_host_names() {
        let old = r#"{"id":"steam","name":"Steam","version":"0.1.0","license":"MIT",
            "runtime":{"kind":"process","program":"p"},"provides":["library"],
            "capabilities":[],"permissions":[]}"#;
        let m: PluginManifest = serde_json::from_str(old).unwrap();
        assert!(m.media_hosts().is_empty());
        let text = serde_json::to_string(&m).unwrap();
        assert!(!text.contains("media_hosts"), "{text}");

        let mut m = manifest();
        m.media_hosts = [
            "CDN1.Epicgames.com",
            "10.0.0.1",
            "0x7f.0x1",
            "1.0x1",
            "127.1",
            "cdn.example.com:8443",
            "user@cdn.example.com",
            "*.example.com",
            "example.com/path",
            "localhost",
            "-a.example.com",
            "a..example.com",
            "",
            "img.itch.zone",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(m.media_hosts(), ["cdn1.epicgames.com", "img.itch.zone"]);
        m.media_hosts = (0..20).map(|i| format!("h{i}.example.com")).collect();
        assert_eq!(m.media_hosts().len(), MAX_MEDIA_HOSTS);
    }
}
