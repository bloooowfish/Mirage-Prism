use super::*;
use crate::editor::interchange::read_preset_json_file;
use crate::editor::repo::strip_preset_ext;
use std::path::{Path, PathBuf};

/// A source that can be held without activating or saving a partially resolved document.
pub struct PresetInput {
    source: InputFormat,
    fallback_name: Option<String>,
    path: Option<PathBuf>,
}

enum InputFormat {
    Legacy(Box<PresetDocument>),
    Layout(Box<MpLayout>),
}

impl PresetInput {
    pub fn read(path: &Path) -> Result<Self> {
        let raw = read_preset_json_file(path)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(strip_preset_ext);
        let mut source = Self::parse(&raw, name)
            .with_context(|| format!("Parsing preset {}", path.display()))?;
        source.path = Some(path.to_owned());
        Ok(source)
    }

    pub fn parse(raw: &str, fallback_name: Option<&str>) -> Result<Self> {
        let root: Value = serde_json::from_str(raw.trim_start_matches('\u{FEFF}'))
            .context("Parsing preset JSON")?;
        let obj = root
            .as_object()
            .context("Preset JSON root must be an object")?;
        let legacy = obj.get("format").and_then(Value::as_str) == Some(PRESET_FORMAT_TAG)
            || ["meta", "shell", "interior"]
                .iter()
                .all(|k| obj.contains_key(*k));
        let source = if legacy {
            let mut doc: PresetDocument = serde_json::from_value(root)?;
            doc.validate_and_sanitize()?;
            InputFormat::Legacy(Box::new(doc))
        } else if [
            "interiorFurniture",
            "exteriorFurniture",
            "houseSize",
            "interiorFixture",
            "exteriorFixture",
        ]
        .iter()
        .any(|k| obj.contains_key(*k))
        {
            InputFormat::Layout(Box::new(serde_json::from_value(root)?))
        } else {
            bail!(
                "Unrecognized preset JSON schema (expected MakePlace/RMP Layout or legacy preset)"
            )
        };
        Ok(Self {
            source,
            fallback_name: fallback_name.map(str::to_owned),
            path: None,
        })
    }

    pub fn requires_catalog(&self) -> bool {
        let InputFormat::Layout(layout) = &self.source else {
            return false;
        };
        !layout.properties.contains_key(MIRAGE_PRISM_PROP_KEY)
            || layout
                .interior_furniture
                .iter()
                .chain(&layout.exterior_furniture)
                .any(requires_furniture_catalog)
    }

    pub fn view_preference_applies(&self) -> bool {
        matches!(&self.source, InputFormat::Layout(l) if !l.properties.contains_key(MIRAGE_PRISM_PROP_KEY)
            && !parse_mp_house_size(&l.house_size).is_single_room()
            && (!l.interior_furniture.is_empty() || l.exterior_furniture.is_empty()))
    }

    pub fn metadata(&self) -> Result<(PresetMetadata, EstateShellConfig, usize, usize)> {
        match &self.source {
            InputFormat::Legacy(d) => Ok((
                d.meta.clone(),
                d.shell.clone(),
                d.interior.furniture.len(),
                d.scope_objects(ZoneScope::Exterior).len(),
            )),
            InputFormat::Layout(layout) => {
                let mut ext = layout_ext(layout, self.fallback_name.as_deref(), None)?;
                if ext.shell.size.is_single_room() {
                    ext.shell.active_scope = ZoneScope::Interior;
                }
                Ok((
                    ext.meta,
                    ext.shell,
                    count_furniture(&layout.interior_furniture),
                    count_furniture(&layout.exterior_furniture),
                ))
            }
        }
    }

    pub fn resolve(self, catalog: Option<&HousingCatalog>) -> Result<PresetDocument> {
        anyhow::ensure!(
            catalog.is_some() || !self.requires_catalog(),
            "A housing catalog is required to resolve the standard MakePlace layout"
        );
        match self.source {
            InputFormat::Legacy(doc) => Ok(*doc),
            InputFormat::Layout(layout) => {
                let mut doc =
                    makeplace_to_document(&layout, self.fallback_name.as_deref(), catalog)
                        .with_context(|| {
                            format!(
                                "Resolving MakePlace source {}",
                                self.path
                                    .as_deref()
                                    .and_then(Path::to_str)
                                    .or(self.fallback_name.as_deref())
                                    .unwrap_or("<input>")
                            )
                        })?;
                doc.validate_and_sanitize()?;
                Ok(doc)
            }
        }
    }
}

fn requires_furniture_catalog(item: &MpFurniture) -> bool {
    item.properties
        .get(MIRAGE_PRISM_PROP_KEY)
        .and_then(|v| v.get("catalog_id"))
        .and_then(Value::as_u64)
        .is_none_or(|id| id == 0)
        || item.attachments.iter().any(requires_furniture_catalog)
}

fn count_furniture(items: &[MpFurniture]) -> usize {
    items
        .iter()
        .map(|item| 1 + count_furniture(&item.attachments))
        .sum()
}
