use std::collections::BTreeMap;
use std::path::Path;

use crate::Result;

#[derive(Debug, Clone)]
pub struct MountSection {
    pub name: String,
    pub namespace: String,
    pub qualifier: String,
    pub required: bool,
    pub folder: Option<String>,
    pub archives: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ModuleFile {
    pub global: BTreeMap<String, String>,
    pub sections: Vec<MountSection>,
}

impl ModuleFile {
    pub fn from_file(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)?;
        Ok(Self::parse(&text))
    }

    pub fn parse(text: &str) -> Self {
        let mut global = BTreeMap::new();
        let mut sections: Vec<MountSection> = Vec::new();
        let mut current_name: Option<String> = None;
        let mut cur_required = false;
        let mut cur_folder: Option<String> = None;
        let mut cur_archives: Vec<(u32, String)> = Vec::new();

        let flush = |name: Option<String>,
                     required: bool,
                     folder: Option<String>,
                     mut archives: Vec<(u32, String)>,
                     out: &mut Vec<MountSection>| {
            if let Some(sec_name) = name
                && !sec_name.eq_ignore_ascii_case("global")
            {
                archives.sort_by_key(|(idx, _)| *idx);
                let mut parts = sec_name.splitn(2, ':');
                let namespace = parts.next().unwrap_or("").to_ascii_lowercase();
                let qualifier = parts.next().unwrap_or("").to_ascii_lowercase();
                out.push(MountSection {
                    name: sec_name,
                    namespace,
                    qualifier,
                    required,
                    folder,
                    archives: archives.into_iter().map(|(_, p)| p).collect(),
                });
            }
        };

        for raw_line in text.lines() {
            let line = raw_line.split(";;").next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                flush(
                    current_name.take(),
                    cur_required,
                    cur_folder.take(),
                    std::mem::take(&mut cur_archives),
                    &mut sections,
                );
                current_name = Some(line[1..line.len() - 1].trim().to_string());
                cur_required = false;
                continue;
            }

            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim();
                let val = v.trim();
                match current_name.as_deref() {
                    Some(sec) if sec.eq_ignore_ascii_case("global") => {
                        global.insert(key.to_string(), val.to_string());
                    }
                    Some(_) => {
                        let kl = key.to_ascii_lowercase();
                        if kl == "folder" && !val.is_empty() {
                            cur_folder = Some(val.to_string());
                        } else if kl == "required" {
                            cur_required = val != "0";
                        } else if let Some(num_str) = kl.strip_prefix("archive.")
                            && let Ok(num) = num_str.parse::<u32>()
                        {
                            cur_archives.push((num, val.to_string()));
                        }
                    }
                    None => {}
                }
            }
        }

        flush(
            current_name,
            cur_required,
            cur_folder,
            cur_archives,
            &mut sections,
        );

        Self { global, sections }
    }
}
