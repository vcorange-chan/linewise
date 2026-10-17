//! Accepted file inputs. Paths refer to owned local copies; no filesystem IO here.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapturedFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileInputManifest {
    pub version: u32,
    pub sealed: bool,
    pub inputs: BTreeMap<String, Option<CapturedFile>>,
}
impl Default for FileInputManifest {
    fn default() -> Self {
        Self {
            version: 1,
            sealed: false,
            inputs: BTreeMap::new(),
        }
    }
}
impl FileInputManifest {
    pub fn valid_extension_of(&self, previous: Option<&Self>) -> bool {
        self.version == 1
            && self.inputs.len() <= 16
            && self.inputs.iter().all(|(role, file)| {
                !role.is_empty()
                    && role.len() <= 32
                    && role.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && file.as_ref().is_none_or(|f| {
                        !f.path.is_empty()
                            && f.path.len() <= 16 * 1024
                            && f.sha256.len() == 64
                            && f.sha256.bytes().all(|b| b.is_ascii_hexdigit())
                    })
            })
            && previous.is_none_or(|old| {
                if old.sealed {
                    return self == old;
                }
                old.version == self.version
                    && old
                        .inputs
                        .iter()
                        .all(|(role, file)| self.inputs.get(role) == Some(file))
            })
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCommandReceipt {
    pub directory: String,
    pub manifest: Option<FileInputManifest>,
    pub result: Option<Vec<u8>>,
}
