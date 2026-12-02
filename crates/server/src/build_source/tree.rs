use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::digest::{Context, SHA1_FOR_LEGACY_USE_ONLY, SHA256};
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize)]
pub(super) struct Snapshot {
    pub repository: String,
    pub commit: String,
    objects: BTreeMap<String, String>,
}

pub(super) struct Entry {
    pub path: String,
    pub oid: String,
    pub kind: &'static str,
    pub body: Option<String>,
}

impl Snapshot {
    fn object(&self, id: &str, kind: &str) -> Result<Vec<u8>, Error> {
        let data = STANDARD
            .decode(self.objects.get(id).ok_or(INVALID)?)
            .map_err(|_| INVALID)?;
        let algorithm = match self.commit.len() {
            40 => &SHA1_FOR_LEGACY_USE_ONLY,
            64 => &SHA256,
            _ => return Err(INVALID),
        };
        let mut hash = Context::new(algorithm);
        hash.update(format!("{kind} {}\0", data.len()).as_bytes());
        hash.update(&data);
        if hex(hash.finish().as_ref()) != id {
            return Err(INVALID);
        }
        Ok(data)
    }

    pub fn entries(&self) -> Result<Vec<Entry>, Error> {
        let commit = self.object(&self.commit, "commit")?;
        let root = commit
            .split(|b| *b == b'\n')
            .next()
            .and_then(|line| line.strip_prefix(b"tree "))
            .ok_or(INVALID)?;
        let mut pending = vec![(
            String::new(),
            std::str::from_utf8(root).map_err(|_| INVALID)?.to_owned(),
        )];
        let mut files = Vec::new();
        let mut paths = HashSet::new();
        let mut bytes = 0usize;
        while let Some((parent, tree)) = pending.pop() {
            let raw = self.object(&tree, "tree")?;
            let mut cursor = raw.as_slice();
            while !cursor.is_empty() {
                let end = cursor.iter().position(|b| *b == 0).ok_or(INVALID)?;
                let (mode, name) = std::str::from_utf8(&cursor[..end])
                    .map_err(|_| INVALID)?
                    .split_once(' ')
                    .ok_or(INVALID)?;
                if name.is_empty()
                    || matches!(name, "." | "..")
                    || name.contains('/')
                    || name.chars().any(char::is_control)
                {
                    return Err(INVALID);
                }
                let path = format!("{parent}{name}");
                if path.len() > 1024 || paths.len() >= 20000 || !paths.insert(path.clone()) {
                    return Err(INVALID);
                }
                let next = end + 1 + self.commit.len() / 2;
                let id = hex(cursor.get(end + 1..next).ok_or(INVALID)?);
                cursor = &cursor[next..];
                let (kind, body) = match mode {
                    "40000" => {
                        pending.push((format!("{path}/"), id));
                        continue;
                    }
                    "160000" => ("submodule", None),
                    "100644" | "100755" | "120000" => {
                        let raw = self.object(&id, "blob")?;
                        bytes += raw.len();
                        if bytes > 24 * 1024 * 1024 {
                            return Err(INVALID);
                        }
                        if mode == "120000" {
                            ("symlink", None)
                        } else if raw.starts_with(b"version https://git-lfs.github.com/spec/v1\n") {
                            ("lfs", None)
                        } else if raw.contains(&0) {
                            ("binary", None)
                        } else {
                            match String::from_utf8(raw) {
                                Ok(text) => ("text", Some(text)),
                                Err(_) => ("binary", None),
                            }
                        }
                    }
                    _ => return Err(INVALID),
                };
                files.push(Entry {
                    path,
                    kind,
                    body,
                    oid: id,
                });
            }
        }
        Ok(files)
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(result, "{byte:02x}").unwrap();
    }
    result
}
