use physis::layer::{Layer, LayerEntryData};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EffectLayout {
    IndoorTerritory,
    Ordinary,
}

impl EffectLayout {
    pub(super) fn territory(indoor_housing: bool) -> Self {
        if indoor_housing {
            Self::IndoorTerritory
        } else {
            Self::Ordinary
        }
    }
}

const CAPTURE_MODEL: &str = "bgcommon/hou/common/envroom/bgparts/env_room.mdl";

// Retail 7.58 indoor LGBs. The cubemap model and its light are independent
// layer members; the format exposes no link between them. Several territory
// IDs share one layout. Unknown lights, including colocated ones, stay live.
const CAPTURE_MODEL_AND_LIGHT: &[(u32, u32)] = &[
    // Mist
    (10876103, 10876104),
    (10876123, 10876125),
    (10876469, 10876470),
    // Lavender Beds
    (10876025, 10876026),
    (10876031, 10876032),
    (10875935, 10875936),
    // Goblet
    (10876490, 10876491),
    (10876493, 10876494),
    (10876495, 10876496),
    // Shirogane
    (10876500, 10876501),
    (10876506, 10876507),
    (10876508, 10876510),
    // Empyreum
    (10876516, 10876517),
    (10876518, 10876522),
    (10876523, 10876524),
    // H1 renovations
    (10948116, 10948117),
    (10948114, 10948113),
    (10948109, 10948110),
    // H2 renovations
    (12469486, 12469487),
    (12470270, 12470269),
    (12470467, 12470466),
    // Apartments and FC rooms
    (10876471, 10876472),
    (10876035, 10876037),
    (10876498, 10876499),
    (10876511, 10876512),
    (10876526, 10876527),
];

pub(crate) fn capture_room_members(layer: &Layer, layout: EffectLayout) -> Vec<u32> {
    let mut hidden = Vec::new();
    if layout != EffectLayout::IndoorTerritory {
        return hidden;
    }
    let has_probe = layer.objects.iter().any(|obj| {
        matches!(&obj.data,
            LayerEntryData::EnvLocation(env) if !env.env_map_asset_path.value.is_empty()
        )
    });
    if !has_probe {
        return hidden;
    }
    for obj in &layer.objects {
        if matches!(&obj.data, LayerEntryData::BgPart(bg) if bg.asset_path.value == CAPTURE_MODEL) {
            hidden.push(obj.instance_id);
            if let Some((_, light)) = CAPTURE_MODEL_AND_LIGHT
                .iter()
                .find(|(id, _)| *id == obj.instance_id)
                && layer.objects.iter().any(|other| {
                    other.instance_id == *light && matches!(other.data, LayerEntryData::Light(_))
                })
            {
                hidden.push(*light);
            }
        }
    }
    hidden
}
