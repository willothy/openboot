//! NixOS bootspec (RFC 125), as found in `<toplevel>/boot.json`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootSpec {
    pub init: PathBuf,
    pub initrd: Option<PathBuf>,
    pub initrd_secrets: Option<PathBuf>,
    pub kernel: PathBuf,
    #[serde(default)]
    pub kernel_params: Vec<String>,
    pub label: String,
}

#[derive(Debug, Deserialize)]
pub struct Document {
    #[serde(rename = "org.nixos.bootspec.v1")]
    pub v1: BootSpec,
    #[serde(rename = "org.nixos.specialisation.v1", default)]
    pub specialisations: BTreeMap<String, Specialisation>,
}

#[derive(Debug, Deserialize)]
pub struct Specialisation {
    #[serde(rename = "org.nixos.bootspec.v1")]
    pub v1: BootSpec,
}

pub fn parse(text: &str) -> serde_json::Result<Document> {
    serde_json::from_str(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_generation_with_specialisation() {
        let doc = parse(
            r#"{
              "org.nixos.bootspec.v1": {
                "init": "/nix/store/aaa-nixos-system/init",
                "initrd": "/nix/store/bbb-initrd-linux-6.18/initrd",
                "initrdSecrets": "/nix/store/ccc-append-initrd-secrets/bin/append-initrd-secrets",
                "kernel": "/nix/store/ddd-linux-6.18/bzImage",
                "kernelParams": ["loglevel=4", "quiet"],
                "label": "NixOS 25.11.20261201.abcdef0 (Linux 6.18.1)",
                "system": "x86_64-linux",
                "toplevel": "/nix/store/aaa-nixos-system"
              },
              "org.nixos.specialisation.v1": {
                "gaming": {
                  "org.nixos.bootspec.v1": {
                    "init": "/nix/store/eee-nixos-system/init",
                    "kernel": "/nix/store/ddd-linux-6.18/bzImage",
                    "kernelParams": [],
                    "label": "NixOS 25.11 (Linux 6.18.1)",
                    "system": "x86_64-linux",
                    "toplevel": "/nix/store/eee-nixos-system"
                  }
                }
              }
            }"#,
        )
        .unwrap();
        assert_eq!(doc.v1.kernel_params, ["loglevel=4", "quiet"]);
        assert!(doc.v1.initrd_secrets.is_some());
        assert!(doc.specialisations["gaming"].v1.initrd.is_none());
    }
}
