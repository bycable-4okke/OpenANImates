//! Shading data for the desktop GL pass. All images use glTF's upper-left UV origin.
use eframe::{egui,glow::{self,HasContext}};
use glam::{Mat4,Quat,Vec2,Vec3};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap,path::Path,sync::{Arc,Mutex,Weak}};
use super::{scene::{Model,Projected,View},rig::decode_image};
#[path="surface_post.rs"]
mod post;

#[derive(Clone,Copy,Deserialize)]
struct TextureRef { index:usize }
#[derive(Clone,Deserialize)]
#[serde(default,rename_all="camelCase")]
struct Layer {
    texture:Option<TextureRef>,mask:Option<TextureRef>,intensity:f32,tint:[f32;3],
    base_mix:f32,bright_cutoff:f32,mask_range:[f32;2],invert_mask:bool,
}
impl Default for Layer {fn default()->Self{Self{texture:None,mask:None,intensity:1.,tint:[1.;3],base_mix:0.,bright_cutoff:0.,mask_range:[0.,1.],invert_mask:false}}}
#[derive(Default,Clone,Deserialize)]
#[serde(default)]
struct Outline {width:f32,color:[f32;3]}
#[derive(Clone,Deserialize)]
#[serde(default,rename_all="camelCase")]
struct FaceShadow {texture:Option<TextureRef>,mask:Option<TextureRef>,offset:f32,threshold:f32,softness:f32,strength:f32,replace_geometry:bool}
impl Default for FaceShadow {fn default()->Self{Self{texture:None,mask:None,offset:0.,threshold:0.,softness:0.05,strength:1.,replace_geometry:false}}}
#[derive(Clone,Deserialize)]
#[serde(default,rename_all="camelCase")]
struct Skin {scatter_color:[f32;3],diffusion:f32,rim_color:[f32;3],rim_intensity:f32,rim_threshold:f32,rim_softness:f32,rim_base_mix:f32,outline_color:Option<[f32;3]>,face_shadow:FaceShadow}
impl Default for Skin {fn default()->Self{Self{scatter_color:[1.;3],diffusion:0.,rim_color:[1.;3],rim_intensity:0.,rim_threshold:0.65,rim_softness:0.1,rim_base_mix:0.,outline_color:None,face_shadow:FaceShadow::default()}}}
#[derive(Clone,Deserialize)]
#[serde(default,rename_all="camelCase")]
struct Toon {
    shadow_color:[f32;3],threshold:f32,softness:f32,additive_matcap:Layer,shadow_matcap:Layer,alpha_matcap:Layer,outline:Outline,skin:Option<Skin>,
    self_shadow_strength: f32,
    shadow_value: f32,
    /// How much of the surface's own colour its highlight takes, 0..1.
    specular_base_mix: Option<f32>,
}
impl Default for Toon {fn default()->Self{Self{shadow_color:[0.68,0.7,0.76],threshold:0.42,softness:0.16,additive_matcap:Default::default(),shadow_matcap:Default::default(),alpha_matcap:Default::default(),outline:Default::default(),skin:None,self_shadow_strength:1.,shadow_value:1.,specular_base_mix:None}}}

#[derive(Clone,Copy)]
struct MapRef {image:usize,sampler:usize}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum MaterialArchetype {
    Highlight,
    FaceSkin,
    BodySkin,
    Hair,
    Eye,
    SheerNylon,
    #[default]
    Cloth,
}

fn classify_material_archetype(
    name: Option<&str>,
    hair: bool,
    nylon: bool,
    skirt: bool,
    cheeks: bool,
    unlit: bool,
    is_blend: bool,
    has_skin_diffusion: bool,
) -> MaterialArchetype {
    if nylon {
        return MaterialArchetype::SheerNylon;
    }
    let raw = name.unwrap_or("");
    let low = raw.to_ascii_lowercase();
    let has_any = |kws: &[&str]| kws.iter().any(|kw| low.contains(kw) || raw.contains(kw));
    if unlit || has_any(&["highlight", "目光", "目影", "shine", "glint", "glass", "lens"]) {
        return MaterialArchetype::Highlight;
    }
    if has_any(&[
        "eye", "iris", "pupil", "sclera", "lash", "brow", "cornea", "tear",
        "mouth", "tongue", "teeth", "tooth", "teetrh", "lip", "blush", "cheek",
        "目", "瞳", "睫", "眉", "口", "舌", "齿", "歯", "白目", "颜2", "顔2",
    ]) {
        return MaterialArchetype::Eye;
    }
    if cheeks || (!hair && has_any(&["face", "head", "颜", "顔"])) {
        return MaterialArchetype::FaceSkin;
    }
    if hair || has_any(&["hair", "bang", "fringe", "ponytail", "twintail", "ear", "髮", "髪", "耳"]) {
        return MaterialArchetype::Hair;
    }
    if is_blend {
        return MaterialArchetype::Highlight;
    }
    if has_any(&["pantyhose", "stocking", "tights", "nylon", "sheer", "タイツ", "ストッキング", "袜"]) {
        return MaterialArchetype::SheerNylon;
    }
    if skirt
        || raw == "体2"
        || has_any(&[
            "metal", "mecha", "armor", "plate", "spike", "skirt", "coat", "shirt",
            "shoe", "boot", "glove", "cloth", "dress", "jacket", "vest", "sweater",
            "ribbon", "bow", "tie", "belt", "发饰", "裙", "衣", "服", "靴",
        ])
    {
        return MaterialArchetype::Cloth;
    }
    if has_skin_diffusion
        || raw == "体"
        || has_any(&["skin", "body", "nail", "neck", "torso", "nipple", "areola", "肌", "皮", "素体", "身体"])
    {
        return MaterialArchetype::BodySkin;
    }
    MaterialArchetype::Cloth
}

fn preset_toon_and_profile(
    preset: crate::profile::ShaderPreset,
    archetype: MaterialArchetype,
    orig_toon: Option<&Toon>,
    orig_profile: Option<SurfaceProfile>,
) -> (Option<Toon>, Option<SurfaceProfile>) {
    use crate::profile::ShaderPreset;
    if preset == ShaderPreset::Model || archetype == MaterialArchetype::Highlight {
        return (orig_toon.cloned(), orig_profile);
    }
    let mut base = orig_toon.cloned().unwrap_or_default();
    let orig_face_shadow = orig_toon
        .and_then(|t| t.skin.as_ref())
        .map(|s| s.face_shadow.clone())
        .unwrap_or_default();
    let keep_zero_outline = orig_toon.is_some_and(|t| t.outline.width <= 1e-4);
    let outline_for = |w: f32, color: [f32; 3]| {
        if keep_zero_outline {
            Outline { width: 0.0, color: [0.0; 3] }
        } else {
            Outline { width: w, color }
        }
    };
    match preset {
        ShaderPreset::Model => unreachable!(),
        ShaderPreset::SoftRim => match archetype {
            MaterialArchetype::Highlight => (orig_toon.cloned(), orig_profile),
            MaterialArchetype::Eye => {
                base.shadow_color = [1.0, 0.90, 0.90];
                base.threshold = 0.0;
                base.softness = 0.05;
                base.self_shadow_strength = 0.0;
                base.shadow_value = 0.88;
                base.specular_base_mix = Some(1.0);
                base.outline = Outline { width: 0.0, color: [0.0; 3] };
                base.skin = None;
                let prof = SurfaceProfile {
                    shadow_strength: 1.0,
                    saturation: 0.20,
                    rim_width: 0.15,
                    rim_bias: 0.061,
                    rim_spread: 0.10,
                    rim_intensity: 0.0,
                    rim_color: [1.0, 1.0, 1.0],
                    rim_base_mix: 0.50,
                    rim_masked: false,
                };
                (Some(base), Some(prof))
            }
            MaterialArchetype::FaceSkin => {
                base.shadow_color = [1.0, 0.86, 0.81];
                base.threshold = -0.28;
                base.softness = 0.56;
                base.self_shadow_strength = 0.0;
                base.shadow_value = 0.84;
                base.specular_base_mix = Some(1.0);
                base.outline = outline_for(0.30, [0.40, 0.20, 0.20]);
                base.skin = Some(Skin {
                    scatter_color: [1.0, 0.82, 0.72],
                    diffusion: 0.22,
                    rim_color: [1.0, 1.0, 1.0],
                    rim_intensity: 0.25,
                    rim_threshold: 0.70,
                    rim_softness: 0.02,
                    rim_base_mix: 0.50,
                    outline_color: Some([0.40, 0.20, 0.20]),
                    face_shadow: orig_face_shadow,
                });
                let prof = SurfaceProfile {
                    shadow_strength: 1.0,
                    saturation: 0.20,
                    rim_width: 0.50,
                    rim_bias: 0.061,
                    rim_spread: 0.10,
                    rim_intensity: 0.25,
                    rim_color: [1.0, 1.0, 1.0],
                    rim_base_mix: 0.50,
                    rim_masked: false,
                };
                (Some(base), Some(prof))
            }
            MaterialArchetype::BodySkin => {
                base.shadow_color = [1.0, 0.86, 0.81];
                base.threshold = 0.18;
                base.softness = 0.40;
                base.self_shadow_strength = 0.65;
                base.shadow_value = 0.84;
                base.specular_base_mix = Some(1.0);
                base.outline = outline_for(0.38, [0.40, 0.20, 0.20]);
                base.skin = Some(Skin {
                    scatter_color: [1.0, 0.82, 0.72],
                    diffusion: 0.30,
                    rim_color: [1.0, 1.0, 1.0],
                    rim_intensity: 0.25,
                    rim_threshold: 0.70,
                    rim_softness: 0.02,
                    rim_base_mix: 0.50,
                    outline_color: Some([0.40, 0.20, 0.20]),
                    face_shadow: FaceShadow::default(),
                });
                let prof = SurfaceProfile {
                    shadow_strength: 1.0,
                    saturation: 0.20,
                    rim_width: 0.15,
                    rim_bias: 0.0,
                    rim_spread: 0.10,
                    rim_intensity: 0.25,
                    rim_color: [1.0, 1.0, 1.0],
                    rim_base_mix: 0.50,
                    rim_masked: false,
                };
                (Some(base), Some(prof))
            }
            MaterialArchetype::Hair => {
                base.shadow_color = [0.94, 0.94, 0.94];
                base.threshold = 0.05;
                base.softness = 0.24;
                base.self_shadow_strength = 0.72;
                base.shadow_value = 0.78;
                base.specular_base_mix = Some(0.856);
                base.outline = outline_for(0.375, [0.38, 0.40, 0.46]);
                base.skin = Some(Skin {
                    scatter_color: [1.0; 3],
                    diffusion: 0.0,
                    rim_color: [1.0, 1.0, 1.0],
                    rim_intensity: 0.25,
                    rim_threshold: 0.70,
                    rim_softness: 0.02,
                    rim_base_mix: 0.50,
                    outline_color: None,
                    face_shadow: FaceShadow::default(),
                });
                let prof = SurfaceProfile {
                    shadow_strength: 0.672,
                    saturation: 0.20,
                    rim_width: 0.50,
                    rim_bias: 0.0,
                    rim_spread: 0.10,
                    rim_intensity: 0.25,
                    rim_color: [1.0, 1.0, 1.0],
                    rim_base_mix: 0.50,
                    rim_masked: false,
                };
                (Some(base), Some(prof))
            }
            MaterialArchetype::SheerNylon | MaterialArchetype::Cloth => {
                let is_sheer = archetype == MaterialArchetype::SheerNylon;
                base.shadow_color = [0.96, 0.96, 0.99];
                base.threshold = 0.02;
                base.softness = 0.24;
                base.self_shadow_strength = 0.8125;
                base.shadow_value = 0.78;
                base.specular_base_mix = Some(0.50);
                base.outline = outline_for(if is_sheer { 0.36 } else { 0.46 }, [0.36, 0.38, 0.45]);
                base.skin = Some(Skin {
                    scatter_color: [1.0; 3],
                    diffusion: 0.0,
                    rim_color: [0.82, 0.84, 1.0],
                    rim_intensity: 0.30,
                    rim_threshold: 0.70,
                    rim_softness: 0.02,
                    rim_base_mix: 0.34,
                    outline_color: None,
                    face_shadow: FaceShadow::default(),
                });
                let prof = SurfaceProfile {
                    shadow_strength: 1.0,
                    saturation: 0.20,
                    rim_width: 0.195,
                    rim_bias: -0.20,
                    rim_spread: 0.155,
                    rim_intensity: 0.32,
                    rim_color: [0.82, 0.84, 1.0],
                    rim_base_mix: 0.34,
                    rim_masked: false,
                };
                (Some(base), Some(prof))
            }
        },
        ShaderPreset::CrispCel => match archetype {
            MaterialArchetype::Highlight => (orig_toon.cloned(), orig_profile),
            MaterialArchetype::Eye => {
                base.shadow_color = [0.96, 0.94, 0.96];
                base.threshold = 0.0;
                base.softness = 0.04;
                base.self_shadow_strength = 0.0;
                base.shadow_value = 0.92;
                base.specular_base_mix = Some(1.0);
                base.outline = Outline { width: 0.0, color: [0.0; 3] };
                base.skin = None;
                (Some(base), None)
            }
            MaterialArchetype::FaceSkin => {
                base.shadow_color = [1.0, 0.88, 0.84];
                base.threshold = -0.18;
                base.softness = 0.26;
                base.self_shadow_strength = 0.0;
                base.shadow_value = 0.88;
                base.specular_base_mix = Some(1.0);
                base.outline = outline_for(0.24, [0.24, 0.18, 0.20]);
                base.skin = Some(Skin {
                    scatter_color: [1.0, 0.84, 0.76],
                    diffusion: 0.16,
                    rim_color: [1.0, 0.96, 0.94],
                    rim_intensity: 0.16,
                    rim_threshold: 0.76,
                    rim_softness: 0.03,
                    rim_base_mix: 0.35,
                    outline_color: Some([0.24, 0.18, 0.20]),
                    face_shadow: orig_face_shadow,
                });
                (Some(base), None)
            }
            MaterialArchetype::BodySkin => {
                base.shadow_color = [0.98, 0.86, 0.82];
                base.threshold = 0.16;
                base.softness = 0.12;
                base.self_shadow_strength = 0.62;
                base.shadow_value = 0.85;
                base.specular_base_mix = Some(1.0);
                base.outline = outline_for(0.30, [0.24, 0.18, 0.20]);
                base.skin = Some(Skin {
                    scatter_color: [1.0, 0.84, 0.76],
                    diffusion: 0.16,
                    rim_color: [1.0, 0.95, 0.92],
                    rim_intensity: 0.18,
                    rim_threshold: 0.76,
                    rim_softness: 0.03,
                    rim_base_mix: 0.35,
                    outline_color: Some([0.24, 0.18, 0.20]),
                    face_shadow: FaceShadow::default(),
                });
                (Some(base), None)
            }
            MaterialArchetype::Hair => {
                base.shadow_color = [0.90, 0.90, 0.96];
                base.threshold = 0.12;
                base.softness = 0.08;
                base.self_shadow_strength = 0.72;
                base.shadow_value = 0.80;
                base.specular_base_mix = Some(0.75);
                base.outline = outline_for(0.32, [0.18, 0.18, 0.24]);
                base.skin = Some(Skin {
                    scatter_color: [1.0; 3],
                    diffusion: 0.0,
                    rim_color: [0.95, 0.96, 1.0],
                    rim_intensity: 0.18,
                    rim_threshold: 0.76,
                    rim_softness: 0.03,
                    rim_base_mix: 0.45,
                    outline_color: None,
                    face_shadow: FaceShadow::default(),
                });
                (Some(base), None)
            }
            MaterialArchetype::SheerNylon | MaterialArchetype::Cloth => {
                let is_sheer = archetype == MaterialArchetype::SheerNylon;
                base.shadow_color = [0.90, 0.91, 0.97];
                base.threshold = 0.14;
                base.softness = 0.07;
                base.self_shadow_strength = 0.78;
                base.shadow_value = 0.78;
                base.specular_base_mix = Some(0.50);
                base.outline = outline_for(if is_sheer { 0.30 } else { 0.36 }, [0.18, 0.18, 0.24]);
                base.skin = Some(Skin {
                    scatter_color: [1.0; 3],
                    diffusion: 0.0,
                    rim_color: [0.88, 0.90, 1.0],
                    rim_intensity: 0.18,
                    rim_threshold: 0.76,
                    rim_softness: 0.03,
                    rim_base_mix: 0.35,
                    outline_color: None,
                    face_shadow: FaceShadow::default(),
                });
                (Some(base), None)
            }
        },
    }
}

#[derive(Clone,Copy,Deserialize)]
#[serde(rename_all="camelCase")]
pub(super) struct SurfaceProfile {
    shadow_strength:f32, saturation:f32, rim_width:f32, rim_bias:f32, rim_spread:f32,
    rim_intensity:f32, rim_color:[f32;3], rim_base_mix:f32,
    /// The rim light keeps to the mask of the additive MatCap layer.
    #[serde(default)] rim_masked:bool,
}
pub(super) fn surface_profile(dir:&Path)->Result<HashMap<String,SurfaceProfile>,String>{
    let name = if dir.join("surface.json").is_file() {
        "surface.json"
    } else if dir.join("ani-surface.json").is_file() {
        "ani-surface.json"
    } else {
        return Ok(HashMap::new());
    };
    serde_json::from_slice(&super::rig::uri_bytes(dir, name, 1024*1024)?)
        .map_err(|e| format!("Параметры материалов ({name}): {e}"))
}
#[derive(Clone,Copy,Deserialize,Default)]
#[serde(rename_all="lowercase")]
enum LightSpace { #[default] View, World }
#[derive(Clone,Copy,Deserialize)]
struct PointLight{position:[f32;3],color:[f32;3],intensity:f32,range:f32}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShadowLight {
    view_direction: [f32; 3],
    radius: f32,
}
#[derive(Clone,Copy,Deserialize)]
#[serde(default)]
struct Bloom{threshold:f32,intensity:f32,tint:[f32;3],iterations:u8,#[serde(rename="saturationBoost")] saturation_boost:Option<f32>}
impl Default for Bloom{fn default()->Self{Self{threshold:1.,intensity:0.,tint:[1.;3],iterations:3,saturation_boost:None}}}
#[derive(Clone,Copy,Deserialize)]
#[serde(default,rename_all="camelCase")]
struct Style{
    base_gain:f32,additional_gain:f32,additional_tint:[f32;3],shadow_strength:f32,shadow_tint:[f32;3],
    rim_gain:f32,rim_tint:[f32;3],rim_mask:f32,outline_width:f32,bloom:Bloom
}
impl Default for Style{fn default()->Self{Self{base_gain:1.,additional_gain:1.,additional_tint:[1.;3],shadow_strength:1.,shadow_tint:[1.;3],rim_gain:1.,rim_tint:[1.;3],rim_mask:1.,outline_width:1.,bloom:Bloom::default()}}}
#[derive(Clone,Copy,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub(super) struct Light {
    direction:[f32;3],color:[f32;3],intensity:f32,additional_intensity:f32,ambient:[f32;3],space:LightSpace,point:Option<PointLight>,style:Option<Style>,
    self_shadow: Option<ShadowLight>,
    /// True when light direction is already expressed in normalized character space (e.g. synthesized VRM/GLB default).
    #[serde(skip)]
    normalized: bool,
}
impl Default for Light {
    fn default()->Self{Self{direction:[-0.4,0.7,0.8],color:[1.;3],intensity:0.31,additional_intensity:0.,ambient:[0.69;3],space:LightSpace::View,point:None,style:None,self_shadow:None,normalized:false}}
}
impl Light {
    pub fn from_document(doc: &gltf::Document)->Result<Option<Self>,String>{
        let value=super::wardrobe::extras(&doc.as_json().extras)?;
        let Some(data)=value.pointer("/openanimates/lighting") else{
            // Give any VRM (0.x or 1.0) or skinned external GLB without custom scene lighting
            // the same front-top key light, 35°/-15° soft self-shadowing, crisp outlines, and
            // warm bloom profile as Ani (matching AniSoftLighting.cs + ani-01.glb).
            let is_vrm = doc.extension_value("VRM").is_some() || doc.extension_value("VRMC_vrm").is_some();
            if is_vrm || doc.skins().next().is_some() {
                return Ok(Some(Self {
                    direction: [0.413, 0.549, 0.727],
                    color: [1.0, 0.988, 0.973],
                    intensity: 1.0,
                    additional_intensity: 0.0,
                    ambient: [0.180, 0.226, 0.307],
                    space: LightSpace::World,
                    point: None,
                    style: Some(Style {
                        base_gain: 1.04,
                        additional_gain: 0.0,
                        additional_tint: [1.0, 1.0, 1.0],
                        shadow_strength: 1.35,
                        shadow_tint: [0.857, 0.825, 1.0],
                        rim_gain: 1.85,
                        rim_tint: [0.880, 0.816, 1.0],
                        rim_mask: 0.434,
                        outline_width: 1.40,
                        bloom: Bloom {
                            threshold: 0.88,
                            intensity: 0.75,
                            tint: [1.0, 0.86, 0.74],
                            iterations: 5,
                            saturation_boost: Some(1.0),
                        },
                    }),
                    self_shadow: Some(ShadowLight {
                        view_direction: [0.212, 0.574, 0.791],
                        radius: 4.0,
                    }),
                    normalized: true,
                }));
            }
            return Ok(None);
        };
        let mut light:Self=serde_json::from_value(data.clone()).map_err(|_|"Неверные поля освещения сцены")?;
        if Vec3::from(light.direction).try_normalize().is_none() ||
            light.self_shadow.is_some_and(|shadow| {
                Vec3::from(shadow.view_direction).try_normalize().is_none()
                    || !(0.0..=16.0).contains(&shadow.radius)
            }) ||
            !light.color.iter().chain(&light.ambient).chain([&light.intensity,&light.additional_intensity]).all(|v|v.is_finite()&&*v>=0.) ||
            light.point.is_some_and(|p|!Vec3::from(p.position).is_finite()||p.range<=0.||!p.range.is_finite()||!p.color.iter().chain([&p.intensity]).all(|v|v.is_finite()&&*v>=0.)){
            return Err("Неверное направление или интенсивность освещения".into());
        }
        // The Ani export includes the room's original accent even when its runtime disables it.
        if doc.materials().any(|m| super::material::ani_face(m.name())) {
            light.point = None;
            // Ani's URP asset uses per-vertex additional lights. Its recovered character
            // forward pass only has an additional-lights variant for per-pixel lighting.
            light.additional_intensity = 0.;
            if let Some(style) = &mut light.style { style.bloom.saturation_boost.get_or_insert(1.); }
        }
        Ok(Some(light))
    }
    fn with_user(mut self, cfg: crate::profile::LightingSettings) -> Self {
        match cfg.shader_preset {
            crate::profile::ShaderPreset::Model => {}
            crate::profile::ShaderPreset::SoftRim => {
                self.color = [1.0, 0.988, 0.973];
                self.intensity = 1.0;
                self.ambient = [0.180, 0.226, 0.307];
                self.style = Some(Style {
                    base_gain: 1.04,
                    additional_gain: 0.0,
                    additional_tint: [1.0, 1.0, 1.0],
                    shadow_strength: 1.35,
                    shadow_tint: [0.857, 0.825, 1.0],
                    rim_gain: 1.85,
                    rim_tint: [0.880, 0.816, 1.0],
                    rim_mask: 0.434,
                    outline_width: 1.40,
                    bloom: Bloom {
                        threshold: 0.88,
                        intensity: 0.75,
                        tint: [1.0, 0.86, 0.74],
                        iterations: 5,
                        saturation_boost: Some(1.0),
                    },
                });
                if self.self_shadow.is_none() {
                    self.self_shadow = Some(ShadowLight {
                        view_direction: [0.212, 0.574, 0.791],
                        radius: 4.0,
                    });
                }
            }
            crate::profile::ShaderPreset::CrispCel => {
                self.color = [1.0, 0.992, 0.985];
                self.intensity = 0.98;
                self.ambient = [0.20, 0.22, 0.28];
                self.style = Some(Style {
                    base_gain: 1.02,
                    additional_gain: 0.0,
                    additional_tint: [1.0, 1.0, 1.0],
                    shadow_strength: 1.25,
                    shadow_tint: [0.88, 0.89, 0.98],
                    rim_gain: 1.15,
                    rim_tint: [0.94, 0.95, 1.0],
                    rim_mask: 0.40,
                    outline_width: 1.10,
                    bloom: Bloom {
                        threshold: 0.93,
                        intensity: 0.28,
                        tint: [1.0, 0.95, 0.90],
                        iterations: 4,
                        saturation_boost: Some(1.0),
                    },
                });
                if self.self_shadow.is_none() {
                    self.self_shadow = Some(ShadowLight {
                        view_direction: [0.212, 0.574, 0.791],
                        radius: 2.8,
                    });
                }
            }
        }
        if !cfg.custom {
            return self;
        }
        let az = cfg.azimuth.clamp(-180.0, 180.0).to_radians();
        let el = cfg.elevation.clamp(-45.0, 85.0).to_radians();
        let dir = Vec3::new(el.cos() * az.sin(), el.sin(), el.cos() * az.cos())
            .try_normalize()
            .unwrap_or(Vec3::new(0.413, 0.549, 0.727));
        self.direction = dir.to_array();
        self.space = LightSpace::View;
        self.intensity = (self.intensity * cfg.intensity.clamp(0.2, 2.0)).max(0.05);
        let amb = cfg.ambient.clamp(0.2, 2.0);
        self.ambient = [
            (self.ambient[0] * amb).min(1.5),
            (self.ambient[1] * amb).min(1.5),
            (self.ambient[2] * amb).min(1.5),
        ];
        let sh_str = cfg.shadow_strength.clamp(0.0, 2.0);
        let sh_soft = cfg.shadow_softness.clamp(0.25, 2.5);
        let rim = cfg.rim_intensity.clamp(0.0, 2.0);
        if let Some(style) = &mut self.style {
            style.shadow_strength = (style.shadow_strength * sh_str).clamp(0.0, 3.0);
            style.rim_gain = (style.rim_gain * rim).clamp(0.0, 4.0);
        }
        let base_rad = self.self_shadow.map_or(4.0, |s| s.radius);
        self.self_shadow = Some(ShadowLight {
            view_direction: dir.to_array(),
            radius: (base_rad * sh_soft).clamp(0.5, 12.0),
        });
        self
    }
}
#[derive(Default)]
pub(super) struct Material {
    archetype: MaterialArchetype,
    profile:Option<SurfaceProfile>, cheeks:bool,
    maps:[Option<MapRef>;13],
    uv:[Vec<Vec2>;5], // Mesh masks, AO, specular, specular color and tangent-space normal UVs.
    toon:Option<Toon>,spec:[f32;3],power:f32,ao:f32,alpha:f32,cutoff:f32,
    mode:u8,double:bool,unlit:bool,hair:bool,nylon:bool,normal_scale:f32,
    /// True when toon parameters came from authored `/extras/openanimates/toon` (not synthesized VRM MToon).
    authored_toon:bool,
    /// The hair's own colour is gold: a dye is corrected for it.
    gold:bool,
    /// The colour of the material itself (sRGB).
    base:[f32;3],
    emissive:[f32;4],
    outline_mix:f32,
    skin_depth_bias:bool,
    blend_order:i32,
}
impl Material {
    /// Clone this real skin material into an opaque untextured inner-leg skin material
    /// that preserves the model's exact toon/skin shader, shadow color, scatter, and rim light.
    pub fn clone_as_inner_skin(&self, skin_color: [f32; 3], vertex_count: usize) -> Self {
        let mut out = Self {
            archetype: MaterialArchetype::BodySkin,
            profile: self.profile,
            cheeks: false,
            maps: [None; 13],
            uv: std::array::from_fn(|_| Vec::new()),
            toon: self.toon.clone(),
            spec: self.spec,
            power: self.power,
            ao: 0.0,
            alpha: 1.0,
            cutoff: 0.5,
            mode: 0,
            double: false,
            unlit: self.unlit,
            hair: false,
            nylon: false,
            normal_scale: 1.0,
            authored_toon: self.authored_toon,
            gold: false,
            base: skin_color,
            emissive: [0.0; 4],
            outline_mix: self.outline_mix,
            skin_depth_bias: true,
            blend_order: 0,
        };
        let _ = vertex_count;
        out.maps[0] = None;
        out
    }

    /// Sample the median skin albedo (sRGB 0..1) from this material's base texture using its mesh UVs.
    pub fn sample_skin_color(
        &self,
        images: &HashMap<usize, image::RgbaImage>,
        uv: &[egui::Pos2],
        indices: &[u32],
    ) -> Option<[f32; 3]> {
        let img = self.maps[0].and_then(|m| images.get(&m.image));
        let Some(img) = img else {
            let [r, g, b] = self.base;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            return (luma > 0.20 && luma < 0.97 && r >= b * 0.95).then_some(self.base);
        };
        let (w, h) = (img.width(), img.height());
        if w == 0 || h == 0 || uv.is_empty() || indices.is_empty() {
            return None;
        }
        let step = (indices.len() / 256).max(1);
        let (mut rs, mut gs, mut bs) = (Vec::new(), Vec::new(), Vec::new());
        for &idx in indices.iter().step_by(step) {
            let Some(&p) = uv.get(idx as usize) else { continue };
            if !p.x.is_finite() || !p.y.is_finite() {
                continue;
            }
            let u = p.x.rem_euclid(1.0);
            let v = p.y.rem_euclid(1.0);
            let px = ((u * w as f32).floor() as u32).min(w - 1);
            let py = ((v * h as f32).floor() as u32).min(h - 1);
            let [pr, pg, pb, pa] = img.get_pixel(px, py).0;
            if pa < 200 {
                continue;
            }
            let r = (pr as f32 / 255.0) * self.base[0];
            let g = (pg as f32 / 255.0) * self.base[1];
            let b = (pb as f32 / 255.0) * self.base[2];
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            // Skip dark lines/pupils/clothing shadows and pure-white sclera highlights.
            if luma >= 0.22 && luma <= 0.96 && r >= b * 0.96 {
                rs.push(r);
                gs.push(g);
                bs.push(b);
            }
        }
        if rs.len() < 8 {
            return None;
        }
        rs.sort_by(f32::total_cmp);
        gs.sort_by(f32::total_cmp);
        bs.sort_by(f32::total_cmp);
        let m = rs.len() / 2;
        Some([rs[m], gs[m], bs[m]])
    }
}
pub(super) struct Assets {
    materials:Vec<Material>,
    images:Mutex<Option<HashMap<usize,image::RgbaImage>>>,
    pub max_side:u32,
    light:Option<Light>,
}
impl Assets {
    pub fn normalize_light(&mut self,basis:Mat4,center:Vec3,scale:f32){
        if let Some(l)=&mut self.light{
            if matches!(l.space,LightSpace::World) && !l.normalized{
                l.direction=basis.transform_vector3(Vec3::from(l.direction)).normalize().to_array();
                if let Some(p)=&mut l.point{
                    p.position=((basis.transform_point3(Vec3::from(p.position))-center)*scale).to_array();
                    p.range*=scale;
                }
            }
        }
    }
    pub fn double_sided(&self, part:usize)->bool { self.materials[part].double }
    pub fn skin_bias(&self, part:usize)->bool { self.materials.get(part).is_some_and(|m| m.skin_depth_bias) }
    /// Whether the package carries the scene light its shadow map is cast from.
    pub fn lit(&self)->bool { self.light.is_some() }
    pub(super) fn new(materials:Vec<Material>,images:HashMap<usize,image::RgbaImage>,light:Option<Light>)->Self{
        let max_side=images.values().map(|i|i.width().max(i.height())).max().unwrap_or(0);
        Self{materials,images:Mutex::new(Some(images)),max_side,light}
    }
}

/// Convert a glTF linear channel (0..1) to sRGB for the fragment shader's sRGB lighting pipeline.
pub(super) fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Reject color/albedo maps mistakenly wired into `normalTexture` (common in MMD->VRM exports).
/// A real tangent-space normal map is strongly blue-dominant (+Z > 0.5 across nearly all texels).
fn looks_like_normal_map(img: &image::RgbaImage) -> bool {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return false;
    }
    let cols = w.min(8);
    let rows = h.min(8);
    let mut count = 0u32;
    let mut b_sum = 0u32;
    let mut b_pos = 0u32;
    for ry in 0..rows {
        let y = ((ry as u64 * 2 + 1) * h as u64 / (rows as u64 * 2)) as u32;
        for rx in 0..cols {
            let x = ((rx as u64 * 2 + 1) * w as u64 / (cols as u64 * 2)) as u32;
            let px = img.get_pixel(x, y).0;
            if px[3] <= 16 {
                continue;
            }
            count += 1;
            b_sum += u32::from(px[2]);
            if px[2] > 128 {
                b_pos += 1;
            }
        }
    }
    if count < 4 {
        return true;
    }
    let mean_b = b_sum as f32 / count as f32;
    let pos_ratio = b_pos as f32 / count as f32;
    mean_b >= 170.0 && pos_ratio >= 0.75
}

struct VrmSynth {
    toon: Option<Toon>,
    profile: Option<SurfaceProfile>,
    spec: [f32; 3],
    emissive: [f32; 4],
    outline_mix: f32,
    blend_order: i32,
    skin_depth_bias: bool,
    unlit: bool,
    skip_normal_map: bool,
    srgb_base: Option<[f32; 3]>,
}

fn vrm_material_toon(
    doc: &gltf::Document,
    mat: &gltf::Material<'_>,
    source: &Value,
    hair: bool,
    nylon: bool,
) -> VrmSynth {
    let empty = VrmSynth {
        toon: None,
        profile: None,
        spec: [0.0; 3],
        emissive: [0.0; 4],
        outline_mix: 1.0,
        blend_order: 0,
        skin_depth_bias: false,
        unlit: false,
        skip_normal_map: false,
        srgb_base: None,
    };
    let is_vrm = doc.extension_value("VRM").is_some() || doc.extension_value("VRMC_vrm").is_some();
    if nylon || (!is_vrm && doc.skins().next().is_none()) {
        return empty;
    }
    let name = mat.name().unwrap_or("");
    let lo = name.to_ascii_lowercase();
    let is_blend = matches!(mat.alpha_mode(), gltf::material::AlphaMode::Blend);

    // Read VRM 0.x MToon (`VRM.materialProperties[idx]`) or VRM 1.0 (`VRMC_materials_mtoon`).
    let v0_mps = doc
        .extension_value("VRM")
        .and_then(|v| v.get("materialProperties"))
        .and_then(|v| v.as_array());
    let v0_mp = v0_mps.and_then(|arr| mat.index().and_then(|i| arr.get(i)));
    let v1_mt = source.pointer("/extensions/VRMC_materials_mtoon");

    // Check whether the model authors selective outlines (if yes, honor explicit 0 widths on
    // linings/shoes/inner meshes; if all materials have outlineMode=0, synthesize anime outlines).
    let doc_has_authored_outlines = if let Some(arr) = v0_mps {
        arr.iter().any(|mp| {
            let fp = mp.get("floatProperties");
            let mode = fp.and_then(|f| f.get("_OutlineWidthMode")).and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i64;
            let w = fp.and_then(|f| f.get("_OutlineWidth")).and_then(|v| v.as_f64()).unwrap_or(0.0);
            mode > 0 && w > 1e-4
        })
    } else {
        doc.as_json().materials.iter().any(|m| {
            serde_json::to_value(m)
                .ok()
                .and_then(|v| v.pointer("/extensions/VRMC_materials_mtoon").cloned())
                .is_some_and(|mt| {
                    let mode = mt.get("outlineWidthMode").and_then(|v| v.as_str()).unwrap_or("none");
                    let w = mt.get("outlineWidthFactor").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    mode != "none" && w > 1e-6
                })
        })
    };

    let mut vrm_outline_mode = 0i64;
    let mut vrm_outline_w = 0.0f32;
    let mut vrm_outline_col_mode = 1i64;
    let mut vrm_outline_col: Option<[f32; 3]> = None;
    let mut vrm_shade_col: Option<[f32; 3]> = None;
    let mut vrm_rim_col: Option<[f32; 3]> = None;
    let mut vrm_matcap_tex: Option<usize> = None;
    let mut vrm_matcap_col: [f32; 3] = [1.0; 3];
    let mut vrm_shift = 0.0f32;
    let mut vrm_toony = 0.85f32;
    let mut blend_order = 0i32;
    let mut skip_normal_map = false;
    let mut srgb_base: Option<[f32; 3]> = None;

    if let Some(mp) = v0_mp {
        if let Some(rq) = mp.get("renderQueue").and_then(|v| v.as_i64()) {
            if is_blend && rq > 0 {
                blend_order = (rq - 3000).clamp(-500, 500) as i32;
            }
        }
        if let Some(kw) = mp.get("keywordMap") {
            if kw.get("_NORMALMAP").and_then(|v| v.as_bool()) == Some(false) {
                skip_normal_map = true;
            }
        }
        if let Some(fp) = mp.get("floatProperties") {
            vrm_outline_mode = fp.get("_OutlineWidthMode").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i64;
            vrm_outline_w = fp.get("_OutlineWidth").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            vrm_outline_col_mode = fp.get("_OutlineColorMode").and_then(|v| v.as_f64()).unwrap_or(1.0).round() as i64;
            vrm_shift = fp.get("_ShadeShift").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            vrm_toony = fp.get("_ShadeToony").and_then(|v| v.as_f64()).unwrap_or(0.85) as f32;
        }
        if let Some(vp) = mp.get("vectorProperties") {
            let rgb = |k: &str| {
                vp.get(k).and_then(|a| a.as_array()).filter(|a| a.len() >= 3).map(|a| [
                    a[0].as_f64().unwrap_or(0.0) as f32,
                    a[1].as_f64().unwrap_or(0.0) as f32,
                    a[2].as_f64().unwrap_or(0.0) as f32,
                ])
            };
            srgb_base = rgb("_Color");
            vrm_outline_col = rgb("_OutlineColor");
            vrm_shade_col = rgb("_ShadeColor");
            vrm_rim_col = rgb("_RimColor").filter(|c| c[0] + c[1] + c[2] > 0.08);
        }
        if let Some(tp) = mp.get("textureProperties") {
            vrm_matcap_tex = tp.get("_SphereAdd").and_then(|v| v.as_u64()).map(|i| i as usize);
        }
    } else if let Some(mt) = v1_mt {
        if is_blend {
            if let Some(off) = mt.get("renderQueueOffsetNumber").and_then(|v| v.as_i64()) {
                blend_order = off.clamp(-500, 500) as i32;
            }
        }
        let mode_str = mt.get("outlineWidthMode").and_then(|v| v.as_str()).unwrap_or("none");
        vrm_outline_mode = i64::from(mode_str != "none");
        vrm_outline_w = mt.get("outlineWidthFactor").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32 * 100.0;
        vrm_outline_col_mode = 1;
        vrm_shift = mt.get("shadingShiftFactor").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        vrm_toony = mt.get("shadingToonyFactor").and_then(|v| v.as_f64()).unwrap_or(0.85) as f32;
        let rgb_srgb = |k: &str| {
            mt.get(k).and_then(|a| a.as_array()).filter(|a| a.len() >= 3).map(|a| [
                linear_to_srgb(a[0].as_f64().unwrap_or(0.0) as f32),
                linear_to_srgb(a[1].as_f64().unwrap_or(0.0) as f32),
                linear_to_srgb(a[2].as_f64().unwrap_or(0.0) as f32),
            ])
        };
        vrm_outline_col = rgb_srgb("outlineColorFactor");
        vrm_shade_col = rgb_srgb("shadeColorFactor");
        vrm_rim_col = rgb_srgb("parametricRimColorFactor").filter(|c| c[0] + c[1] + c[2] > 0.08);
        vrm_matcap_tex = mt.pointer("/matcapTexture/index").and_then(|v| v.as_u64()).map(|i| i as usize);
        if let Some(mc) = rgb_srgb("matcapFactor") {
            vrm_matcap_col = mc;
        }
    }

    let is_eye_or_mouth = [
        "eye", "iris", "pupil", "sclera", "lash", "brow", "highlight", "tear",
        "mouth", "tongue", "teeth", "tooth", "lip", "blush", "cheek",
        "目", "瞳", "睫", "眉", "口", "舌", "齿", "歯", "白目", "颜2", "顔2",
    ]
    .iter()
    .any(|kw| lo.contains(kw) || name.contains(kw));
    let is_highlight = (!hair && is_blend && !is_eye_or_mouth)
        || ["highlight", "目光", "目影", "shine", "glint", "glass", "lens"]
            .iter()
            .any(|kw| lo.contains(kw) || name.contains(kw));
    if is_highlight {
        // Keep transparent overlays, eye highlights, and eye shadows unlit with no outline.
        return VrmSynth {
            blend_order,
            unlit: true,
            skip_normal_map,
            srgb_base,
            ..empty
        };
    }

    // Separate face from body skin (matching Ani_Face.mat vs Ani_Body.mat + AniSoftLighting.cs).
    let is_face = !hair
        && !is_eye_or_mouth
        && ["face", "head", "颜", "顔"]
            .iter()
            .any(|kw| lo.contains(kw) || name.contains(kw));
    let is_body_skin = !hair
        && !is_eye_or_mouth
        && !is_face
        && (name == "体"
            || ["skin", "body", "肌", "皮", "素体", "身体"]
                .iter()
                .any(|kw| lo.contains(kw) || name.contains(kw)));
    let is_skin = is_face || is_body_skin;

    if is_eye_or_mouth {
        // Match Ani_Eyes_Brows.mat: zero self-shadow, zero rim, zero outline, zero specular,
        // warm tint in profile shadow, and subtle 5.8% albedo emission so sclera/iris stay bright.
        return VrmSynth {
            toon: Some(Toon {
                shadow_color: [1.0, 0.90, 0.90],
                threshold: 0.0,
                softness: 0.05,
                outline: Outline { width: 0.0, color: [0.0; 3] },
                self_shadow_strength: 0.0,
                shadow_value: 0.88,
                specular_base_mix: Some(1.0),
                ..Default::default()
            }),
            profile: Some(SurfaceProfile {
                shadow_strength: 1.0,
                saturation: 0.20,
                rim_width: 0.15,
                rim_bias: 0.061,
                rim_spread: 0.10,
                rim_intensity: 0.0,
                rim_color: [1.0, 1.0, 1.0],
                rim_base_mix: 0.50,
                rim_masked: false,
            }),
            spec: [0.0; 3],
            emissive: [0.0, 0.0, 0.0, 0.058],
            outline_mix: 1.0,
            blend_order,
            skin_depth_bias: false,
            unlit: false,
            skip_normal_map,
            srgb_base,
        };
    }

    // Build crisp anime outline color & width; honor explicit 0 width when the model authors outlines selectively.
    let explicit_zero_outline = doc_has_authored_outlines && (vrm_outline_mode <= 0 || vrm_outline_w <= 1e-4);
    let has_outline_col = vrm_outline_col.is_some_and(|c| c[0] + c[1] + c[2] > 0.12);
    let clean_outline_col = |fallback: [f32; 3]| -> [f32; 3] {
        match vrm_outline_col {
            Some(c) if c[0] + c[1] + c[2] > 0.12 => [
                c[0].clamp(0.24, 0.72),
                c[1].clamp(0.18, 0.72),
                c[2].clamp(0.18, 0.75),
            ],
            _ => fallback,
        }
    };
    let (outline_w, outline_c) = if explicit_zero_outline {
        (0.0, [0.0; 3])
    } else if is_face {
        let w = if vrm_outline_mode > 0 && vrm_outline_w > 0.0 {
            (vrm_outline_w * 2.6).clamp(0.24, 0.36)
        } else {
            0.30
        };
        (w, [0.40, 0.20, 0.20])
    } else if is_body_skin {
        let w = if vrm_outline_mode > 0 && vrm_outline_w > 0.0 {
            (vrm_outline_w * 2.8).clamp(0.30, 0.48)
        } else {
            0.38
        };
        (w, [0.40, 0.20, 0.20])
    } else if hair {
        let w = if vrm_outline_mode > 0 && vrm_outline_w > 0.0 {
            (vrm_outline_w * 1.9).clamp(0.32, 0.46)
        } else {
            0.375
        };
        (w, clean_outline_col([0.38, 0.40, 0.46]))
    } else {
        let w = if vrm_outline_mode > 0 && vrm_outline_w > 0.0 {
            (vrm_outline_w * 2.3).clamp(0.36, 0.54)
        } else {
            0.46
        };
        (w, clean_outline_col([0.36, 0.38, 0.45]))
    };
    let outline_mix = if vrm_outline_col_mode == 0 && has_outline_col && !is_skin {
        0.30
    } else {
        1.0
    };

    // Map MToon shadeShift / shadeToony around AniSoftLighting.cs + Ani material curves.
    let threshold = if is_face {
        (-0.28 - vrm_shift * 0.14).clamp(-0.38, -0.14)
    } else if is_body_skin {
        (0.18 - vrm_shift * 0.20).clamp(0.06, 0.24)
    } else if hair {
        (0.05 - vrm_shift * 0.20).clamp(-0.04, 0.16)
    } else {
        (0.02 - vrm_shift * 0.20).clamp(-0.06, 0.16)
    };
    let softness = if is_face {
        (0.56 + (1.0 - vrm_toony.clamp(0.0, 1.0)) * 0.16).clamp(0.48, 0.72)
    } else if is_skin {
        (0.38 + (1.0 - vrm_toony.clamp(0.0, 1.0)) * 0.16).clamp(0.32, 0.46)
    } else {
        (0.22 + (1.0 - vrm_toony.clamp(0.0, 1.0)) * 0.18).clamp(0.18, 0.34)
    };
    let default_shadow = if is_skin {
        [1.0, 0.86, 0.81]
    } else if hair {
        [0.94, 0.94, 0.94]
    } else {
        [0.96, 0.96, 0.99]
    };
    let shadow_color = match vrm_shade_col {
        Some(c) if (c[0] < 0.95 || c[1] < 0.95 || c[2] < 0.95) && (c[0] + c[1] + c[2] > 0.3) => [
            default_shadow[0] * 0.60 + c[0].clamp(0.4, 1.0) * 0.40,
            default_shadow[1] * 0.60 + c[1].clamp(0.4, 1.0) * 0.40,
            default_shadow[2] * 0.60 + c[2].clamp(0.4, 1.0) * 0.40,
        ],
        _ => default_shadow,
    };

    // Match Ani_Face / Ani_Body skin scattering and ani-surface.json depth-rim profiles.
    let skin = if is_skin {
        Some(Skin {
            scatter_color: [1.0, 0.82, 0.72],
            diffusion: if is_face { 0.20 } else { 0.30 },
            rim_color: [1.0, 1.0, 1.0],
            rim_intensity: 0.25,
            rim_threshold: 0.70,
            rim_softness: 0.02,
            rim_base_mix: 0.50,
            outline_color: Some(outline_c),
            face_shadow: FaceShadow::default(),
        })
    } else {
        Some(Skin {
            scatter_color: [1.0; 3],
            diffusion: 0.0,
            rim_color: vrm_rim_col.unwrap_or(if hair { [1.0, 1.0, 1.0] } else { [0.82, 0.84, 1.0] }),
            rim_intensity: if hair { 0.25 } else { 0.30 },
            rim_threshold: 0.70,
            rim_softness: 0.02,
            rim_base_mix: if hair { 0.50 } else { 0.34 },
            outline_color: None,
            face_shadow: FaceShadow::default(),
        })
    };

    let profile = Some(if is_face {
        SurfaceProfile {
            shadow_strength: 1.0,
            saturation: 0.20,
            rim_width: 0.50,
            rim_bias: 0.061,
            rim_spread: 0.10,
            rim_intensity: 0.25,
            rim_color: [1.0, 1.0, 1.0],
            rim_base_mix: 0.50,
            rim_masked: false,
        }
    } else if is_body_skin {
        SurfaceProfile {
            shadow_strength: 1.0,
            saturation: 0.20,
            rim_width: 0.15,
            rim_bias: 0.0,
            rim_spread: 0.10,
            rim_intensity: 0.25,
            rim_color: [1.0, 1.0, 1.0],
            rim_base_mix: 0.50,
            rim_masked: false,
        }
    } else if hair {
        SurfaceProfile {
            shadow_strength: 0.672,
            saturation: 0.20,
            rim_width: 0.50,
            rim_bias: 0.0,
            rim_spread: 0.10,
            rim_intensity: 0.25,
            rim_color: [1.0, 1.0, 1.0],
            rim_base_mix: 0.50,
            rim_masked: false,
        }
    } else {
        SurfaceProfile {
            shadow_strength: 1.0,
            saturation: 0.20,
            rim_width: 0.195,
            rim_bias: -0.20,
            rim_spread: 0.155,
            rim_intensity: 0.30,
            rim_color: vrm_rim_col.unwrap_or([0.82, 0.84, 1.0]),
            rim_base_mix: 0.34,
            rim_masked: false,
        }
    });

    let mut additive_matcap = Layer::default();
    if let Some(tex_idx) = vrm_matcap_tex {
        additive_matcap.texture = Some(TextureRef { index: tex_idx });
        additive_matcap.intensity = 0.85;
        additive_matcap.tint = vrm_matcap_col;
        additive_matcap.base_mix = 0.0;
    }

    let (spec, spec_base_mix) = if is_face {
        ([0.0; 3], Some(1.0))
    } else if is_body_skin {
        ([0.05, 0.05, 0.05], Some(1.0))
    } else if hair {
        ([0.14, 0.14, 0.14], Some(0.856))
    } else {
        ([0.08, 0.08, 0.08], Some(0.50))
    };

    VrmSynth {
        toon: Some(Toon {
            shadow_color,
            threshold,
            softness,
            additive_matcap,
            outline: Outline { width: outline_w, color: outline_c },
            skin,
            // Match Ani_Face (`_SelfShadowIntensityForFace = 0`) vs Ani_Body (0.65) vs Hair/Cloth (0.8125).
            self_shadow_strength: if is_face { 0.0 } else if is_body_skin { 0.65 } else { 0.8125 },
            shadow_value: if is_skin { 0.84 } else { 0.78 },
            specular_base_mix: spec_base_mix,
            ..Default::default()
        }),
        profile,
        spec,
        emissive: [0.0; 4],
        outline_mix,
        blend_order,
        skin_depth_bias: is_body_skin,
        unlit: false,
        skip_normal_map,
        srgb_base,
    }
}

pub(super) fn load(doc:&gltf::Document,p:&gltf::Primitive,buffers:&[Vec<u8>],dir:&Path,images:&mut HashMap<usize,image::RgbaImage>,budget:&mut usize,hair:bool,nylon:bool,skirt:bool,count:usize,profiles:&HashMap<String,SurfaceProfile>)->Result<Material,String>{
    let mat=p.material();
    let source=mat.index().map(|i|serde_json::to_value(&doc.as_json().materials[i])).transpose().map_err(|e|e.to_string())?.unwrap_or(Value::Null);
    let mut toon:Option<Toon>=source.pointer("/extras/openanimates/toon").cloned().map(serde_json::from_value).transpose().map_err(|_|"Некорректные слои toon-материала")?;
    let authored_toon = toon.is_some();
    let mut force_unlit = false;
    let mut synth_profile: Option<SurfaceProfile> = None;
    let mut synth_spec = [0.0f32; 3];
    let mut synth_emissive = [0.0f32; 4];
    let mut synth_outline_mix = 1.0f32;
    let mut synth_blend_order = 0i32;
    let mut synth_skin_bias = false;
    let mut synth_skip_normal = false;
    let mut synth_srgb_base: Option<[f32; 3]> = None;
    if toon.is_none() {
        let synth = vrm_material_toon(doc, &mat, &source, hair, nylon);
        toon = synth.toon;
        force_unlit = synth.unlit;
        synth_profile = synth.profile;
        synth_spec = synth.spec;
        synth_emissive = synth.emissive;
        synth_outline_mix = synth.outline_mix;
        synth_blend_order = synth.blend_order;
        synth_skin_bias = synth.skin_depth_bias;
        synth_skip_normal = synth.skip_normal_map;
        synth_srgb_base = synth.srgb_base;
    }
    let lace = super::material::ani_lace(mat.name());
    let mut profile = mat.name().and_then(|name| profiles.get(name)).copied().or(synth_profile);
    if let Some(params) = &mut profile {
        if lace { params.rim_color = super::material::gray(params.rim_color); }
    }
    let cheeks = super::material::ani_face(mat.name()) && dir.join("Blush.png").is_file();
    if cheeks {
        if let std::collections::hash_map::Entry::Vacant(slot) = images.entry(usize::MAX) {
            let bytes = super::rig::uri_bytes(dir, "Blush.png", 4 * 1024 * 1024)?;
            slot.insert(super::rig::decode_pixels(&bytes, budget)?);
        }
    }
    use super::material::gray;
    if let Some(t) = &mut toon {
        if lace {
            t.shadow_color = gray(t.shadow_color);
            t.additive_matcap.tint = gray(t.additive_matcap.tint);
            t.alpha_matcap.tint = gray(t.alpha_matcap.tint);
            if let Some(skin) = &mut t.skin {
                skin.rim_color = gray(skin.rim_color);
            }
        }
        if super::material::ani_face(mat.name()) && t.skin.is_some() {
            t.shadow_color = [1., 0.86, 0.81];
        }
    }
    let spec=&source["extensions"]["KHR_materials_specular"];
    let ids=|v:&Value|v["index"].as_u64().map(|i|i as usize);
    let mut idx=[None;13];
    idx[0]=mat.pbr_metallic_roughness().base_color_texture().map(|i|i.texture().index());
    if let Some(t)=&toon{
        if let Some(s)=&t.skin{
            idx[11]=s.face_shadow.texture.map(|v|v.index);
            idx[12]=s.face_shadow.mask.map(|v|v.index);
        }
        if !t.outline.width.is_finite() || t.outline.width<0. || t.outline.color.iter().any(|v|!v.is_finite()||*v<0.) {return Err("Неверная обводка материала".into());}
        for (k,layer) in [&t.additive_matcap,&t.shadow_matcap,&t.alpha_matcap].into_iter().enumerate(){
            idx[1+k*2]=layer.texture.map(|v|v.index);
            idx[2+k*2]=layer.mask.map(|v|v.index);
            if !layer.intensity.is_finite()||layer.intensity<0.||layer.tint.iter().any(|v|!v.is_finite()||*v<0.)||layer.mask_range[0]>layer.mask_range[1]{return Err("Неверные параметры MatCap".into());}
        }
    }
    let aux=[&source["occlusionTexture"],&spec["specularTexture"],&spec["specularColorTexture"],&source["normalTexture"]];
    let mut uv:[Vec<Vec2>;5]=Default::default();
    if [idx[2],idx[4],idx[6],idx[11]].iter().any(Option::is_some){
        uv[0]=p.reader(|b|Some(buffers[b.index()].as_slice())).read_tex_coords(0).ok_or("Для маски MatCap нужен TEXCOORD_0")?.into_f32().map(Vec2::from).collect();
    }
    for (k,v) in aux.into_iter().enumerate(){
        // Skip normalTexture if VRM explicitly disabled _NORMALMAP or wired baseColorTexture into it.
        if k == 3 && (synth_skip_normal || (ids(v).is_some() && ids(v) == idx[0])) {
            continue;
        }
        idx[7+k]=ids(v);
        if let Some(map)=super::material::Map::load(v,doc,p,buffers,dir,images,budget)?{uv[k+1]=map.uv;}
    }
    if uv.iter().any(|v|!v.is_empty()&&(v.len()!=count||v.iter().any(|uv|!uv.is_finite()))){return Err("Недопустимые UV материала".into());}
    let mut maps=[None;13];
    for (slot,id) in idx.into_iter().enumerate(){
        let Some(id)=id else{continue};
        let tex=doc.textures().nth(id).ok_or("Индекс текстуры материала вне диапазона")?;
        let image=tex.source().index();
        if let std::collections::hash_map::Entry::Vacant(e)=images.entry(image){
            e.insert(decode_image(tex.source(),dir,buffers,budget)?);
        }
        let wrap=|w|match w{gltf::texture::WrappingMode::ClampToEdge=>0,gltf::texture::WrappingMode::Repeat=>1,gltf::texture::WrappingMode::MirroredRepeat=>2};
        let s=tex.sampler();
        let sampler=wrap(s.wrap_s())+3*wrap(s.wrap_t())+9*usize::from(s.mag_filter()==Some(gltf::texture::MagFilter::Nearest));
        maps[slot]=Some(MapRef{image,sampler});
    }
    // Reject bogus normal maps (e.g. MMD->VRM converters putting color diffuse textures into _BumpMap).
    let mut normal_scale = mat.normal_texture().map_or(0., |m| m.scale());
    if let Some(nmap) = maps[10] {
        let same_as_base = maps[0].is_some_and(|b| b.image == nmap.image);
        let invalid_pixels = images.get(&nmap.image).is_some_and(|img| !looks_like_normal_map(img));
        if same_as_base || (!authored_toon && invalid_pixels) {
            maps[10] = None;
            uv[4].clear();
            normal_scale = 0.0;
        }
    }
    let pbr=mat.pbr_metallic_roughness();
    let mut specular=mat.specular().map(|s|s.specular_color_factor().map(|v|v*s.specular_factor())).unwrap_or([0.;3]);
    if !authored_toon && specular == [0.; 3] {
        specular = synth_spec;
    }
    if lace {
        specular = gray(specular);
    }
    let raw_base = pbr.base_color_factor();
    let base = if let Some(c) = synth_srgb_base {
        c
    } else if !authored_toon {
        [linear_to_srgb(raw_base[0]), linear_to_srgb(raw_base[1]), linear_to_srgb(raw_base[2])]
    } else {
        [raw_base[0], raw_base[1], raw_base[2]]
    };
    let power = if !authored_toon && mat.specular().is_none() && toon.is_some() {
        if hair { 32.0 } else { 24.0 }
    } else {
        2. + 126. * (1. - pbr.roughness_factor()).powi(2)
    };
    let unlit = force_unlit || (mat.unlit() && toon.is_none());
    let is_blend = !nylon && matches!(mat.alpha_mode(), gltf::material::AlphaMode::Blend);
    let has_skin_diffusion = toon
        .as_ref()
        .and_then(|t| t.skin.as_ref())
        .is_some_and(|s| s.diffusion > 0.01);
    let archetype = if source.pointer("/extras/openanimates/toon/skinLighting").and_then(Value::as_str) == Some("face") {
        MaterialArchetype::FaceSkin
    } else { classify_material_archetype(
        mat.name(),
        hair,
        nylon,
        skirt,
        cheeks,
        unlit,
        is_blend,
        has_skin_diffusion,
    ) };
    Ok(Material{archetype,maps,uv,profile,cheeks,unlit,toon,spec:specular,
        power,ao:mat.occlusion_texture().map_or(0.,|o|o.strength()),
        alpha:raw_base[3],base,emissive:synth_emissive,outline_mix:synth_outline_mix,skin_depth_bias:synth_skin_bias,cutoff:mat.alpha_cutoff().unwrap_or(0.5),double:mat.double_sided()||nylon||skirt,hair,authored_toon,gold:hair&&mat.name().is_some_and(|name|name.to_ascii_lowercase().contains("hair_01")),normal_scale,
        // The lace skirt is drawn over the underlying layers at the fork's explicit queue offset;
        // VRM transparent layers follow their authored renderQueue / renderQueueOffsetNumber.
        blend_order: if mat.name() == Some("Ani_Cloth_outfit_02_sheer") { 10 } else { synth_blend_order },
        nylon,mode:if nylon {2} else {
            let raw_mode = match mat.alpha_mode(){gltf::material::AlphaMode::Opaque=>0,gltf::material::AlphaMode::Mask=>1,gltf::material::AlphaMode::Blend=>2};
            // Never put opaque-textured Hair into the transparent pass (`mode == 2`): doing so skips
            // `cameraDepth`, causing `depthRim` to flood all non-bangs hair with flat white rim light.
            if raw_mode == 2 && archetype == MaterialArchetype::Hair && raw_base[3] >= 0.995 {
                let tex_opaque = maps[0]
                    .and_then(|b| images.get(&b.image))
                    .is_none_or(|img| img.pixels().all(|px| px[3] >= 250));
                if tex_opaque { 0 } else { 1 }
            } else {
                raw_mode
            }
        }})
}
#[derive(Clone,Copy)]
pub(super) struct Face {pub part:usize,pub ids:[usize;3],pub blend:Option<[Vec3;3]>,pub normals:[Vec3;3],pub double_sided:bool,pub skin:bool}
// Sub-surface depth bias for a body skin underlay beneath closely fitted garments/skirts.
pub(super) const SKIN_DEPTH_BIAS:f32=0.0012;
struct Range {material:usize,start:i32,count:i32}
/// Opacity of the shadow thrown on the backdrop.
const BACKDROP_SHADE:f32=0.30;
/// The wall stands at least this far behind the hips, metres.
const WALL_DISTANCE:f32=0.50;
/// The wall keeps this clearance from the furthest point of the body, metres.
const WALL_CLEARANCE:f32=0.12;
/// A quad over the view and the two planes the fragment stage shades, in view space.
struct Catcher {start:i32,count:i32,wall:[f32;4],floor:[f32;4],unit:[f32;2],span:f32,metre:f32}
pub(super) struct Geometry {
    blush:f32,metre:f32,shadow_direction:Vec3,
    light: Light,
    shader_preset: crate::profile::ShaderPreset,
    has_light: bool,
    self_shadow_scale: f32,
    vertices:Vec<f32>,solid:Vec<Range>,blend:Vec<Range>,outline_scale:f32,
    hair_dye_from:Option<[f32;3]>,
    hair_dye:Option<[f32;3]>,
    hair_dye_mix:f32,
    clip_scale:[f32;3],clip_offset:[f32;3],light_direction:Vec3,
    shadow_matrix:Mat4,head_light:Vec3,point:Vec3,
    nylon_masks:HashMap<usize,Arc<super::nylon::Mask>>,
    catcher:Option<Catcher>,
}
const FLOATS_PER_VERTEX:usize=22;
impl Geometry{
    pub fn new(model:&Model,faces:&[Projected],assets:&Assets,view:View,rect:egui::Rect,lighting:crate::profile::LightingSettings)->Self{
        let mut solid=Vec::with_capacity(faces.len());let mut blend=Vec::new();
        let rotation=view.rot();
        let light=assets.light.unwrap_or_default().with_user(lighting);
        let has_light = assets.light.is_some()
            || lighting.custom
            || lighting.shader_preset != crate::profile::ShaderPreset::Model;
        let self_shadow_scale = if lighting.custom { lighting.shadow_strength.clamp(0.0, 1.5) } else { 1.0 };
        let direction=Vec3::from(light.direction).normalize();
        let light_direction=match light.space{LightSpace::View=>direction,LightSpace::World=>rotation*direction};
        let shadow_direction = light.self_shadow.map_or(light_direction, |shadow| {
            Vec3::from(shadow.view_direction).normalize()
        });
        let light_rotation=Quat::from_rotation_arc(shadow_direction,Vec3::Z);
        let mut lo=Vec3::splat(f32::INFINITY);
        let mut hi=Vec3::splat(f32::NEG_INFINITY);
        let part=|idx:usize|model.fragment_faces.get(idx).map_or(assets.materials.len(),|f|f.part);
        let rotated_unique: Vec<Vec3> = model.unique.iter().map(|&p| rotation * p).collect();
        let face_rotated = |idx: usize| -> [Vec3; 3] {
            match model.indexed.get(idx) {
                Some(ids) if ids[0] != u32::MAX => ids.map(|j| rotated_unique[j as usize]),
                _ => model.faces[idx].vertices.map(|v| rotation * v),
            }
        };
        let catcher_info = model.ground.filter(|_| has_light && model.metre > 0. && !model.hide_shadow).map(|(hips, floor)| {
            let metre = model.metre;
            let mut away = rotation.inverse() * Vec3::NEG_Z;
            away.y = 0.;
            let away = away.try_normalize().unwrap_or(Vec3::NEG_Z);
            let under = Vec3::new(hips.x, floor, hips.z);
            let rot_away = rotation * away;
            let under_proj = (rotation * under).dot(rot_away);
            (metre, away, under, rot_away, under_proj)
        });
        let base_wall_dist = if lighting.wall_distance.is_finite() {
            lighting.wall_distance.clamp(0.15, 2.50)
        } else {
            WALL_DISTANCE
        };
        let mut wall_distance = catcher_info.map_or(0., |(metre, ..)| base_wall_dist * metre);
        let mut max_z=1f32;
        for &(depth,points,_,_,surface) in faces{
            let Some(s)=surface else{continue};
            let idx=s.source;
            let rp=face_rotated(idx);
            for p in rp{
                max_z=max_z.max(p.z.abs());
                if has_light{
                    let q=light_rotation*p;
                    lo=lo.min(q);hi=hi.max(q);
                }
                if let Some((metre, _, _, rot_away, under_proj)) = catcher_info {
                    wall_distance = wall_distance.max(p.dot(rot_away) - under_proj + WALL_CLEARANCE * metre);
                }
            }
            let m=part(idx);
            if assets.materials.get(m).map_or(model.faces[idx].color.a()<255,|m|m.mode==2){blend.push((depth,idx,points));}
            else{solid.push((idx,points));}
        }
        if !solid.windows(2).all(|w| part(w[0].0) <= part(w[1].0)) {
            solid.sort_by_key(|(idx,_)|part(*idx));
        }
        let blend_order = |idx: usize| assets.materials.get(part(idx)).map_or(0, |m| m.blend_order);
        blend.sort_by(|a, b| {
            blend_order(a.1)
                .cmp(&blend_order(b.1))
                .then_with(|| a.0.total_cmp(&b.0))
                .then_with(|| a.1.cmp(&b.1))
        });
        let blend: Vec<(usize, [egui::Pos2; 3])> = blend.into_iter().map(|(_, idx, pts)| (idx, pts)).collect();
        let inv_w = 2. / rect.width();
        let inv_h = 2. / rect.height();
        let left = rect.left();
        let top = rect.top();
        let inv_max_z = 1. / (max_z + 0.01);
        let has_nylon_faces = !model.nylon_faces.is_empty();
        let mut vertices=Vec::with_capacity(faces.len()*3*FLOATS_PER_VERTEX);
        let mut pack=|list:Vec<(usize,[egui::Pos2;3])>|{
            let mut ranges:Vec<Range>=vec![];
            for (idx,points) in list{
                let f=&model.faces[idx];let m=part(idx);
                if ranges.last().is_none_or(|r|r.material!=m){ranges.push(Range{material:m,start:(vertices.len()/FLOATS_PER_VERTEX) as i32,count:0});}
                ranges.last_mut().unwrap().count+=3;
                let tag=model.fragment_faces.get(idx);
                let geo=if tag.is_none_or(|t|t.normals.iter().any(|n|n.length_squared()==0.)){
                    (f.vertices[1]-f.vertices[0]).cross(f.vertices[2]-f.vertices[0]).normalize_or_zero()
                }else{Vec3::ZERO};
                let surface=model.surfaces.get(idx).copied().flatten();
                let color=f.color.to_srgba_unmultiplied().map(|v|v as f32*(1./255.));
                let nface=if has_nylon_faces{model.nylon_faces.get(&idx)}else{None};
                let mat_info=assets.materials.get(m);
                let is_nylon_mat=mat_info.is_some_and(|mat|mat.nylon);
                let bias=if tag.is_some_and(|f|f.skin){SKIN_DEPTH_BIAS}else{0.};
                let rp=face_rotated(idx);
                for k in 0..3 {
                    let normal=tag.map_or(geo,|t|t.normals[k]);
                    let normal=rotation*if normal.length_squared()>0.{normal}else{geo};
                    let base_uv=surface.map_or([0.;2],|s|[s.uv[k].x,s.uv[k].y]);
                    let mut uv5=[[0f32;2];5];
                    for i in 0..5 {
                        let uv = if i == 0 && nface.is_some() {
                            nface.unwrap().mask_uv[k]
                        } else if i == 0 && is_nylon_mat {
                            Vec2::from(base_uv)
                        } else if let (Some(t), Some(mat)) = (tag, mat_info) {
                            let channel = &mat.uv[i];
                            let get = |id| channel.get(id).copied().unwrap_or(Vec2::ZERO);
                            if let Some(blend) = t.blend {
                                let w = blend[k];
                                get(t.ids[0]) * w.x + get(t.ids[1]) * w.y + get(t.ids[2]) * w.z
                            } else {
                                get(t.ids[k])
                            }
                        } else {
                            Vec2::ZERO
                        };
                        uv5[i]=uv.to_array();
                    }
                    let n_arr=normal.to_array();
                    vertices.extend_from_slice(&[
                        (points[k].x-left)*inv_w-1.,
                        1.-(points[k].y-top)*inv_h,
                        (bias-rp[k].z)*inv_max_z,
                        n_arr[0],n_arr[1],n_arr[2],
                        color[0],color[1],color[2],color[3],
                        base_uv[0],base_uv[1],
                        uv5[0][0],uv5[0][1],
                        uv5[1][0],uv5[1][1],
                        uv5[2][0],uv5[2][1],
                        uv5[3][0],uv5[3][1],
                        uv5[4][0],uv5[4][1],
                    ]);
                }
            }
            ranges
        };
        let solid=pack(solid);let blend=pack(blend);
        let catcher=catcher_info.filter(|_|lo.is_finite()).map(|(metre,away,under,..)|{
            let plane=|normal:Vec3,point:Vec3|{let n=rotation*normal;[n.x,n.y,n.z,n.dot(rotation*point)]};
            let start=(vertices.len()/FLOATS_PER_VERTEX) as i32;
            for [x,y] in [[-1f32,-1.],[1.,-1.],[-1.,1.],[1.,-1.],[1.,1.],[-1.,1.]]{
                vertices.extend([x,y,0.]);
                vertices.extend([0f32;FLOATS_PER_VERTEX-3]);
            }
            let span=(hi-lo)+Vec3::splat(0.04);
            let wall = if !lighting.wall_shadow {
                [0., 0., 0., 1e9]
            } else {
                plane(away, under + away * wall_distance)
            };
            Catcher{start,count:6,wall,floor:plane(Vec3::Y,under),unit:[1./span.x,1./span.y],span:span.z,metre}
        });
        let shadow_matrix=if lo.is_finite(){
            let span=(hi-lo)+Vec3::splat(0.04);
            Mat4::from_scale(Vec3::new(2.,2.,-2.)/span)
                *Mat4::from_translation(-(lo+hi)*0.5)*Mat4::from_quat(light_rotation)
        }else{Mat4::IDENTITY};
        let head=rotation*model.head_axes.unwrap_or(Quat::IDENTITY);
        let point=light.point.map_or(Vec3::ZERO,|p|match light.space{LightSpace::World=>rotation*Vec3::from(p.position),LightSpace::View=>Vec3::from(p.position)});
        Self{blush:model.blush,metre:model.metre,shadow_direction,light,shader_preset:lighting.shader_preset,has_light,self_shadow_scale,vertices,solid,blend,outline_scale:view.scale/250.,clip_scale:[rect.width()/(2.*view.scale),rect.height()/(2.*view.scale),-(max_z+0.01)],
            clip_offset:[(rect.center().x-view.center.x)/view.scale,(view.center.y-rect.center().y)/view.scale,0.],hair_dye_from:model.hair_dye_from,hair_dye:model.hair_dye,hair_dye_mix:model.hair_dye_mix,shadow_matrix,light_direction,head_light:head.inverse()*light_direction,point,nylon_masks:model.nylon_masks.clone(),catcher}
    }
}

struct Resident {owner:Arc<Assets>,textures:HashMap<usize,glow::Texture>}
struct NylonTexture { texture:glow::Texture, source:Weak<super::nylon::Mask> }
const SHADOW_SIZE:i32=1024;
struct Shadow {fbo:glow::Framebuffer,depth:glow::Texture,size:[i32;2]}
impl Shadow{
    unsafe fn new(gl:&glow::Context)->Result<Self,String>{Self::sized(gl,[SHADOW_SIZE;2])}
    unsafe fn sized(gl:&glow::Context,size:[i32;2])->Result<Self,String>{
        let fbo=gl.create_framebuffer()?;
        let depth=gl.create_texture()?;
        let previous=gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
        let previous_read=gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
        gl.bind_texture(glow::TEXTURE_2D,Some(depth));
        gl.tex_image_2d(glow::TEXTURE_2D,0,glow::DEPTH_COMPONENT24 as i32,size[0],size[1],0,glow::DEPTH_COMPONENT,glow::UNSIGNED_INT,glow::PixelUnpackData::Slice(None));
        for (param,value) in [(glow::TEXTURE_MIN_FILTER,glow::NEAREST),(glow::TEXTURE_MAG_FILTER,glow::NEAREST),(glow::TEXTURE_WRAP_S,glow::CLAMP_TO_EDGE),(glow::TEXTURE_WRAP_T,glow::CLAMP_TO_EDGE)]{
            gl.tex_parameter_i32(glow::TEXTURE_2D,param,value as i32);
        }
        gl.bind_framebuffer(glow::FRAMEBUFFER,Some(fbo));
        gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER,glow::DEPTH_ATTACHMENT,glow::TEXTURE_2D,Some(depth),0);
        gl.draw_buffers(&[glow::NONE]);
        gl.read_buffer(glow::NONE);
        let complete=gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER)==glow::FRAMEBUFFER_COMPLETE;
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,previous);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER,previous_read);
        if !complete{
            gl.delete_texture(depth);gl.delete_framebuffer(fbo);
            return Err("Не удалось создать карту глубины направленного света".into());
        }
        Ok(Self{fbo,depth,size})
    }
}
pub(super) struct Renderer {
    program:glow::Program,vao:glow::VertexArray,buffer:glow::Buffer,
    locations:HashMap<&'static str,glow::UniformLocation>,
    white:glow::Texture,samplers:Vec<glow::Sampler>,
    resident:Mutex<Option<Resident>>,
    uploaded:Mutex<Weak<Geometry>>,
    nylon_textures:Mutex<HashMap<usize,NylonTexture>>,
    shadow:Shadow,
    /// Depth of the view, a texel per pixel of it: the rim light is found by it.
    camera_depth:Mutex<Shadow>,
    post:Option<post::Post>,
}
impl Renderer{
    pub unsafe fn new(gl:&glow::Context)->Result<Self,String>{
        let header=if gl.version().is_embedded{"#version 300 es\nprecision highp float;\nprecision highp int;\n"}else{"#version 330 core\n"};
        let program=gl.create_program()?;
        for (kind,src) in [(glow::VERTEX_SHADER,include_str!("surface.vert")),(glow::FRAGMENT_SHADER,include_str!("surface.frag"))]{
            let shader=gl.create_shader(kind)?;gl.shader_source(shader,&format!("{header}{src}"));gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader){let err=gl.get_shader_info_log(shader);gl.delete_shader(shader);gl.delete_program(program);return Err(err);}
            gl.attach_shader(program,shader);gl.delete_shader(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program){let err=gl.get_program_info_log(program);gl.delete_program(program);return Err(err);}
        let vao=gl.create_vertex_array()?;let buffer=gl.create_buffer()?;
        gl.bind_vertex_array(Some(vao));gl.bind_buffer(glow::ARRAY_BUFFER,Some(buffer));
        let mut offset=0;
        for (index,size) in [3,3,4,2,4,4,2].into_iter().enumerate(){
            gl.enable_vertex_attrib_array(index as u32);gl.vertex_attrib_pointer_f32(index as u32,size,glow::FLOAT,false,(FLOATS_PER_VERTEX*4) as i32,offset);offset+=size*4;
        }
        gl.bind_vertex_array(None);
        let white=Self::texture(gl,1,1,&[255;4])?;
        let wrap=[glow::CLAMP_TO_EDGE,glow::REPEAT,glow::MIRRORED_REPEAT];
        let max_aniso = if gl.supported_extensions().iter().any(|e| e.contains("texture_filter_anisotropic")) {
            gl.get_parameter_f32(glow::MAX_TEXTURE_MAX_ANISOTROPY_EXT).clamp(1.0, 8.0)
        } else {
            1.0
        };
        let mut samplers=vec![];
        for filter in [glow::LINEAR,glow::NEAREST]{for t in wrap{for s in wrap{
            let sampler=gl.create_sampler()?;
            let minified=if filter==glow::LINEAR{glow::LINEAR_MIPMAP_LINEAR}else{filter};
            for (param,v) in [(glow::TEXTURE_MAG_FILTER,filter),(glow::TEXTURE_MIN_FILTER,minified),(glow::TEXTURE_WRAP_S,s),(glow::TEXTURE_WRAP_T,t)]{gl.sampler_parameter_i32(sampler,param,v as i32);}
            if filter==glow::LINEAR && max_aniso > 1.0 {
                gl.sampler_parameter_f32(sampler, glow::TEXTURE_MAX_ANISOTROPY_EXT, max_aniso);
            }
            samplers.push(sampler);
        }}}
        // For images that have no smaller copies of themselves: the stocking's damage and the cheeks.
        let plain=gl.create_sampler()?;
        for (param,v) in [(glow::TEXTURE_MAG_FILTER,glow::LINEAR),(glow::TEXTURE_MIN_FILTER,glow::LINEAR),(glow::TEXTURE_WRAP_S,glow::CLAMP_TO_EDGE),(glow::TEXTURE_WRAP_T,glow::CLAMP_TO_EDGE)]{gl.sampler_parameter_i32(plain,param,v as i32);}
        samplers.push(plain);
        gl.use_program(Some(program));
        for (i,name) in ["baseMap","addMap","addMask","shadowMap","shadowMask","alphaMap","alphaMask","aoMap","specMap","specColorMap","normalMap","faceMap","faceMask","casterDepth","detailMap","cameraDepth"].into_iter().enumerate(){
            gl.uniform_1_i32(gl.get_uniform_location(program,name).as_ref(),i as i32);
        }
        let locations=["cameraPass","casterBias","blush","rimDepth","metre","shadowDirection","shadowHSV","outlineStep","alphaMode","lighting","shadowColor","specColor","surface","outlineColor","emissive","outlineMix","addStyle","maskRange","addTint","alphaTint","capStyle","normalInfo","clipScale","clipOffset","lightDir","lightColor","ambient","sceneLight","shadowPass","shadowMatrix","pointPosition","pointRadiance","pointRange","scatterColor","skinShape","rimColor","rimBaseMix","rimMasked","faceParams","faceReplace","headLight","styleParams","styleShadow","hairDye","shadowTuning","specBaseMix","nylon","nylonMask","nylonOrigin","nylonScale","catcher","catcherStyle","wallPlane","floorPlane","catcherSpan","frameCorner"].into_iter().filter_map(|k|gl.get_uniform_location(program,k).map(|l|(k,l))).collect();
        gl.use_program(None);
        let shadow=Shadow::new(gl)?;
        let camera_depth=Shadow::new(gl)?;
        let post=match post::Post::new(gl,header){
            Ok(post)=>Some(post),
            Err(e)=>{eprintln!("OpenANImates HDR post-processing unavailable: {e}");None}
        };
        Ok(Self{program,vao,buffer,white,samplers,locations,resident:Mutex::default(),uploaded:Mutex::default(),nylon_textures:Mutex::default(),shadow,camera_depth:Mutex::new(camera_depth),post})
    }
    unsafe fn texture(gl:&glow::Context,w:i32,h:i32,bytes:&[u8])->Result<glow::Texture,String>{
        let texture=gl.create_texture()?;gl.bind_texture(glow::TEXTURE_2D,Some(texture));
        gl.tex_image_2d(glow::TEXTURE_2D,0,glow::RGBA8 as i32,w,h,0,glow::RGBA,glow::UNSIGNED_BYTE,glow::PixelUnpackData::Slice(Some(bytes)));
        let error=gl.get_error();
        // Smaller copies for a surface drawn smaller than its image: without them fine patterns crawl.
        if error==glow::NO_ERROR {gl.generate_mipmap(glow::TEXTURE_2D);}
        if error!=glow::NO_ERROR {
            gl.delete_texture(texture);
            return Err(format!("Не удалось загрузить текстуру поверхности ({w}×{h}, OpenGL {error:#x})"));
        }
        Ok(texture)
    }
    pub unsafe fn install(&self,gl:&glow::Context,owner:&Arc<Assets>)->Result<(),String>{
        let mut resident=self.resident.lock().unwrap();
        if resident.as_ref().is_some_and(|r|Arc::ptr_eq(&r.owner,owner)){return Ok(());}
        // Startup can precede egui's first input frame. These textures belong to this GL context.
        let limit = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).max(0) as u32;
        if owner.max_side > limit {
            return Err(format!("Размер текстуры {} превышает лимит OpenGL {limit}", owner.max_side));
        }
        let mut source=owner.images.lock().unwrap();
        let mut textures=HashMap::new();
        for (&id,img) in source.as_ref().ok_or("Данные текстур недоступны")?{
            match Self::texture(gl,img.width() as i32,img.height() as i32,img.as_raw()){
                Ok(texture)=>{textures.insert(id,texture);}
                Err(e)=>{for (_,t) in textures{gl.delete_texture(t);}return Err(e);}
            }
        }
        source.take();
        let layers=owner.materials.iter().filter_map(|m|m.toon.as_ref());
        let caps=layers.clone().map(|t| [&t.additive_matcap,&t.shadow_matcap,&t.alpha_matcap].iter().filter(|l|l.texture.is_some()).count()).sum::<usize>();
        let outlines=layers.filter(|t|t.outline.width>0.).count();
        eprintln!("OpenANImates surface=fragment-gl installed primitives={} images={} matcap_layers={} outlined_primitives={} scene_light={} shadow_resolution={} point_light={} normal_mapped={} skin_shaded={} face_gradients={}",owner.materials.len(),textures.len(),caps,outlines,owner.light.is_some(),if owner.light.is_some(){SHADOW_SIZE}else{0},owner.light.is_some_and(|l|l.point.is_some()),owner.materials.iter().filter(|m|m.maps[10].is_some()).count(),owner.materials.iter().filter(|m|m.toon.as_ref().is_some_and(|t|t.skin.is_some())).count(),owner.materials.iter().filter(|m|m.maps[11].is_some()).count());
        if let Some(old)=resident.replace(Resident{owner:owner.clone(),textures}){for (_,t) in old.textures{gl.delete_texture(t);}}
        for (_,map) in self.nylon_textures.lock().unwrap().drain() {gl.delete_texture(map.texture);}
        Ok(())
    }
    pub unsafe fn clear(&self,gl:&glow::Context){
        *self.uploaded.lock().unwrap()=Weak::new();
        if let Some(old)=self.resident.lock().unwrap().take(){for (_,t) in old.textures{gl.delete_texture(t);}}
        for (_,map) in self.nylon_textures.lock().unwrap().drain() {gl.delete_texture(map.texture);}
    }
    pub unsafe fn destroy(&self,gl:&glow::Context){
        if let Some(p)=&self.post{p.destroy(gl);}
        gl.delete_framebuffer(self.shadow.fbo);gl.delete_texture(self.shadow.depth);
        {let depth=self.camera_depth.lock().unwrap();gl.delete_framebuffer(depth.fbo);gl.delete_texture(depth.depth);}
        self.clear(gl);for &s in &self.samplers{gl.delete_sampler(s);}
        gl.delete_texture(self.white);gl.delete_buffer(self.buffer);gl.delete_vertex_array(self.vao);gl.delete_program(self.program);
    }
    pub fn callback(self:&Arc<Self>,rect:egui::Rect,corner_radius:f32,geo:Arc<Geometry>,assets:Arc<Assets>)->egui::PaintCallback{
        let this=self.clone();
        egui::PaintCallback{rect,callback:Arc::new(eframe::egui_glow::CallbackFn::new(move|_,p| unsafe{this.draw(p.gl(),&geo,&assets,rect,corner_radius)}))}
    }
    unsafe fn draw(&self,gl:&glow::Context,geo:&Arc<Geometry>,assets:&Arc<Assets>,rect:egui::Rect,corner_radius:f32){
        let resident=self.resident.lock().unwrap();
        let Some(res)=resident.as_ref().filter(|r|Arc::ptr_eq(&r.owner,assets))else{return};
        let mut camera_depth=self.camera_depth.lock().unwrap();
        let mut mask_textures=self.nylon_textures.lock().unwrap();
        mask_textures.retain(|part,map| {
            if geo.nylon_masks.contains_key(part) {true}
            else {gl.delete_texture(map.texture);false}
        });
        gl.active_texture(glow::TEXTURE0+14);
        for (&part,mask) in &geo.nylon_masks {
            if let std::collections::hash_map::Entry::Vacant(entry)=mask_textures.entry(part) {
                let Ok(texture)=gl.create_texture() else {continue};
                entry.insert(NylonTexture {texture,source:Weak::new()});
            }
            let texture=mask_textures.get_mut(&part).unwrap();
            if texture.source.as_ptr()!=Arc::as_ptr(mask) {
                let bytes=std::slice::from_raw_parts(mask.pixels.as_ptr().cast::<u8>(),std::mem::size_of_val(mask.pixels.as_slice()));
                let unpack=gl.get_parameter_i32(glow::UNPACK_ALIGNMENT);
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT,1);
                gl.bind_texture(glow::TEXTURE_2D,Some(texture.texture));
                gl.tex_image_2d(glow::TEXTURE_2D,0,glow::RG8 as i32,mask.size[0] as i32,mask.size[1] as i32,0,glow::RG,glow::UNSIGNED_BYTE,glow::PixelUnpackData::Slice(Some(bytes)));
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT,unpack);
                texture.source=Arc::downgrade(mask);
            }
        }
        gl.bind_vertex_array(Some(self.vao));gl.bind_buffer(glow::ARRAY_BUFFER,Some(self.buffer));
        // Contiguous f32 attributes with the exact stride configured on the VAO.
        let mut uploaded=self.uploaded.lock().unwrap();
        let changed=uploaded.as_ptr()!=Arc::as_ptr(geo);
        if changed {
            let data=std::slice::from_raw_parts(geo.vertices.as_ptr().cast::<u8>(),std::mem::size_of_val(geo.vertices.as_slice()));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER,data,glow::STREAM_DRAW);
            *uploaded=Arc::downgrade(geo);
        }
        gl.use_program(Some(self.program));gl.enable(glow::DEPTH_TEST);gl.depth_func(glow::LEQUAL);
        gl.depth_mask(true);gl.clear_depth_f32(1.0);gl.clear(glow::DEPTH_BUFFER_BIT);
        let light=geo.light;
        let style=light.style.unwrap_or_default();
        let additional=Vec3::from(style.additional_tint)*style.additional_gain;
        let key=Vec3::from(light.color)*(Vec3::splat(light.intensity)+light.additional_intensity*additional);
        let fill=light.point.map_or(Vec3::ZERO,|p|Vec3::from(p.color)*p.intensity*additional);
        for (name,[x,y,z]) in [("clipScale",geo.clip_scale),("clipOffset",geo.clip_offset),("lightDir",geo.light_direction.to_array()),("ambient",light.ambient),("lightColor",key.to_array()),("headLight",geo.head_light.to_array()),("pointPosition",geo.point.to_array()),("pointRadiance",fill.to_array()),("styleShadow",style.shadow_tint)]{
            gl.uniform_3_f32(self.locations.get(name),x,y,z);
        }
        gl.uniform_1_i32(self.locations.get("sceneLight"),i32::from(geo.has_light));
        gl.uniform_3_f32_slice(self.locations.get("shadowDirection"), &geo.shadow_direction.to_array());
        gl.uniform_1_f32(self.locations.get("metre"), geo.metre.max(0.0001));
        gl.uniform_3_f32(self.locations.get("frameCorner"), rect.width().max(1.), rect.height().max(1.), corner_radius.max(0.));
        gl.uniform_4_f32(self.locations.get("styleParams"),style.base_gain,style.shadow_strength,style.rim_mask,if light.style.is_some(){1.}else{0.});
        gl.uniform_1_f32(self.locations.get("pointRange"),light.point.map_or(0.,|p|p.range));
        gl.uniform_matrix_4_f32_slice(self.locations.get("shadowMatrix"),false,&geo.shadow_matrix.to_cols_array());
        // What throws a shadow is drawn a texel and a half behind itself, so that a cloth seen
        // from both sides does not shade itself in bands. Together with the step of the receiver
        // this is the clearance the scene it comes from keeps.
        let row=|i:usize|Vec3::new(geo.shadow_matrix.x_axis[i],geo.shadow_matrix.y_axis[i],geo.shadow_matrix.z_axis[i]).length();
        gl.uniform_1_f32(self.locations.get("casterBias"),2.6*2.*row(2)/(row(0).max(1e-6)*SHADOW_SIZE as f32));
        let update_shadow=geo.has_light&&changed;
        let mut viewport=[0;4];
        let scissor=gl.is_enabled(glow::SCISSOR_TEST);
        let framebuffer=if update_shadow{
            gl.get_parameter_i32_slice(glow::VIEWPORT,&mut viewport);
            let current=gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,Some(self.shadow.fbo));
            gl.viewport(0,0,SHADOW_SIZE,SHADOW_SIZE);gl.disable(glow::SCISSOR_TEST);
            gl.enable(glow::POLYGON_OFFSET_FILL);gl.polygon_offset(2.2,4.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            current
        }else{None};
        let fallback=Material{alpha:1.,double:true,power:2.,outline_mix:1.,..Default::default()};
        let plain=Toon::default();
        let skin_default=Skin::default();
        let mut post_frame=None;
        for pass in 0..7 {
            let caster=pass<3;
            if caster && !update_shadow{continue;}
            if pass==2 && update_shadow{
                // As fine as the picture: a coarser depth shows on the rim as steps.
                let size=[viewport[2].clamp(1,8192),viewport[3].clamp(1,8192)];
                if camera_depth.size!=size {
                    if let Ok(fresh)=Shadow::sized(gl,size) {
                        gl.delete_framebuffer(camera_depth.fbo);gl.delete_texture(camera_depth.depth);
                        *camera_depth=fresh;
                    }
                }
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,Some(camera_depth.fbo));
                gl.viewport(0,0,camera_depth.size[0],camera_depth.size[1]);
                gl.disable(glow::POLYGON_OFFSET_FILL);
                gl.clear(glow::DEPTH_BUFFER_BIT);
            }
            gl.uniform_1_i32(self.locations.get("cameraPass"),i32::from(pass==2));
            gl.active_texture(glow::TEXTURE0+15);
            gl.bind_sampler(15,None);
            gl.bind_texture(glow::TEXTURE_2D,Some(if caster { self.white } else { camera_depth.depth }));
            if pass==3 && update_shadow{
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,framebuffer);
                gl.viewport(viewport[0],viewport[1],viewport[2],viewport[3]);
                if scissor{gl.enable(glow::SCISSOR_TEST);}
                gl.disable(glow::POLYGON_OFFSET_FILL);
            }
            if pass==3 {
                // Under the character: her shadow on the floor and the wall behind her.
                if let Some(catcher)=&geo.catcher {
                    gl.uniform_1_i32(self.locations.get("shadowPass"),0);
                    gl.uniform_1_i32(self.locations.get("catcher"),1);
                    gl.uniform_4_f32(self.locations.get("catcherStyle"),BACKDROP_SHADE,catcher.metre,catcher.unit[0],catcher.unit[1]);
                    gl.uniform_4_f32_slice(self.locations.get("wallPlane"),&catcher.wall);
                    gl.uniform_4_f32_slice(self.locations.get("floorPlane"),&catcher.floor);
                    gl.uniform_1_f32(self.locations.get("catcherSpan"),catcher.span);
                    gl.uniform_2_f32(self.locations.get("outlineStep"),0.,0.);
                    gl.active_texture(glow::TEXTURE0+13);
                    gl.bind_sampler(13,None);
                    gl.bind_texture(glow::TEXTURE_2D,Some(self.shadow.depth));
                    gl.disable(glow::DEPTH_TEST);gl.depth_mask(false);gl.disable(glow::CULL_FACE);gl.enable(glow::BLEND);
                    gl.draw_arrays(glow::TRIANGLES,catcher.start,catcher.count);
                    gl.uniform_1_i32(self.locations.get("catcher"),0);
                    gl.enable(glow::DEPTH_TEST);
                }
            }
            if pass==3 && light.style.is_some(){
                post_frame=self.post.as_ref().and_then(|p|p.begin(gl));
            }
            gl.uniform_1_i32(self.locations.get("shadowPass"),i32::from(caster));
            gl.active_texture(glow::TEXTURE0+13);
            gl.bind_sampler(13,None);
            gl.bind_texture(glow::TEXTURE_2D,if caster{Some(self.white)}else{Some(self.shadow.depth)});
            let outlines=pass==3 || pass==5;
            let transparent=pass==1 || pass>=5;
            gl.depth_mask(caster || !transparent);
            if transparent && !caster{gl.enable(glow::BLEND);}else{gl.disable(glow::BLEND);}
            for range in if transparent{&geo.blend}else{&geo.solid}{
                let material=assets.materials.get(range.material);
                let m=material.unwrap_or(&fallback);
                let (override_toon, override_profile) = if geo.shader_preset == crate::profile::ShaderPreset::Model {
                    (None, m.profile)
                } else {
                    preset_toon_and_profile(geo.shader_preset, m.archetype, m.toon.as_ref(), m.profile)
                };
                let effective_toon = override_toon.as_ref().or(m.toon.as_ref());
                let t=effective_toon.unwrap_or(&plain);
                if outlines && (m.nylon || m.unlit || t.outline.width<=0.){continue;}
                // A single-sided surface throws its shadow by its far side: the lit side never shades itself.
                let far_side=outlines || pass<2;
                if outlines||!m.double{gl.enable(glow::CULL_FACE);gl.cull_face(if far_side{glow::FRONT}else{glow::BACK});}else{gl.disable(glow::CULL_FACE);}
                for (i,map) in m.maps.iter().take(if caster{1}else{m.maps.len()}).enumerate(){
                    let texture=map.and_then(|m|res.textures.get(&m.image).copied()).unwrap_or(self.white);
                    gl.active_texture(glow::TEXTURE0+i as u32);gl.bind_texture(glow::TEXTURE_2D,Some(texture));
                    gl.bind_sampler(i as u32,Some(self.samplers[map.map_or(0,|m|m.sampler)]));
                }
                let u=|name:&str|self.locations.get(name);
                let mask=geo.nylon_masks.get(&range.material).zip(mask_textures.get(&range.material));
                gl.uniform_1_i32(u("nylon"),i32::from(m.nylon));
                gl.uniform_1_i32(u("nylonMask"),i32::from(mask.is_some()));
                gl.active_texture(glow::TEXTURE0+14);
                gl.bind_sampler(14,self.samplers.last().copied());
                let cheek_texture = m.cheeks.then(|| res.textures.get(&usize::MAX).copied()).flatten();
                gl.bind_texture(glow::TEXTURE_2D,Some(mask.map_or(cheek_texture.unwrap_or(self.white),|(_,texture)|texture.texture)));
                gl.uniform_1_f32(u("blush"),if cheek_texture.is_some(){geo.blush}else{0.});
                if let Some((mask,_))=mask {
                    gl.uniform_2_f32(u("nylonOrigin"),mask.origin.x,mask.origin.y);
                    gl.uniform_2_f32(u("nylonScale"),mask.texels_per_uv.x,mask.texels_per_uv.y);
                }
                let vec3=|name:&str,v:[f32;3]|gl.uniform_3_f32(u(name),v[0],v[1],v[2]);
                let bit=|v|if v{1.}else{0.};
                let width=if outlines{t.outline.width*style.outline_width*geo.outline_scale}else{0.};
                gl.uniform_2_f32(u("outlineStep"),width*2./rect.width(),width*2./rect.height());
                gl.uniform_4_f32(u("alphaMode"),m.alpha,m.cutoff,if material.is_none()&&transparent{2.}else{m.mode as f32},bit(material.is_none()));
                if caster{
                    gl.draw_arrays(glow::TRIANGLES,range.start,range.count);
                    continue;
                }
                gl.uniform_4_f32(u("lighting"),t.threshold,t.softness,bit(effective_toon.is_some()),bit(m.unlit));
                let hair_mode = if !m.hair { 0. } else if m.authored_toon || m.gold { 1. } else { 2. };
                gl.uniform_4_f32(u("surface"),m.power,m.ao,hair_mode,bit(outlines));
                gl.uniform_4_f32(u("emissive"),m.emissive[0],m.emissive[1],m.emissive[2],m.emissive[3]);
                gl.uniform_1_f32(u("outlineMix"),m.outline_mix);
                gl.uniform_2_f32(u("normalInfo"),bit(m.maps[10].is_some()),m.normal_scale);
                let skin=t.skin.as_ref().unwrap_or(&skin_default);
                let mix=geo.hair_dye_mix.clamp(0.,1.);
                let (dye_blended, dye_strength) = if hair_mode > 1.5 {
                    let from_active = f32::from(geo.hair_dye_from.is_some());
                    let to_active = f32::from(geo.hair_dye.is_some());
                    let strength = from_active + (to_active - from_active) * mix;
                    let rgb = match (geo.hair_dye_from, geo.hair_dye) {
                        (Some(a), Some(b)) => [
                            a[0] + (b[0] - a[0]) * mix,
                            a[1] + (b[1] - a[1]) * mix,
                            a[2] + (b[2] - a[2]) * mix,
                        ],
                        (Some(a), None) => a,
                        (None, Some(b)) => b,
                        (None, None) => m.base,
                    };
                    (rgb, strength)
                } else {
                    let dye_color=|opt:Option<[f32;3]>|opt.map_or(m.base,|dye|if m.gold{[dye[0]*0.84,dye[1]*1.07,dye[2]*1.47]}else{dye});
                    let dye_from=dye_color(geo.hair_dye_from);
                    let dye_to=dye_color(geo.hair_dye);
                    ([
                        dye_from[0]+(dye_to[0]-dye_from[0])*mix,
                        dye_from[1]+(dye_to[1]-dye_from[1])*mix,
                        dye_from[2]+(dye_to[2]-dye_from[2])*mix,
                    ], 1.)
                };
                gl.uniform_4_f32(u("hairDye"),dye_blended[0],dye_blended[1],dye_blended[2],dye_strength);
                vec3("shadowColor",t.shadow_color);vec3("specColor",m.spec);vec3("outlineColor",skin.outline_color.unwrap_or(t.outline.color));
                gl.uniform_3_f32(
                    u("shadowTuning"),
                    light.self_shadow.map_or(1., |shadow| shadow.radius),
                    (t.self_shadow_strength * geo.self_shadow_scale).clamp(0., 1.),
                    t.shadow_value.clamp(0., 1.),
                );
                // Hair has always taken most of its own colour into its shine; other surfaces shine white unless told.
                gl.uniform_1_f32(u("specBaseMix"),t.specular_base_mix.unwrap_or(if m.hair{0.856}else{0.}).clamp(0.,1.));
                let params=override_profile;
                let rim_color=params.map_or(skin.rim_color,|p|p.rim_color);
                vec3("scatterColor",skin.scatter_color);vec3("rimColor",(Vec3::from(rim_color)*Vec3::from(style.rim_tint)).to_array());
                gl.uniform_4_f32(u("skinShape"),skin.diffusion,params.map_or(skin.rim_intensity,|p|p.rim_intensity)*style.rim_gain,skin.rim_threshold,skin.rim_softness);
                gl.uniform_1_f32(u("rimBaseMix"),params.map_or(skin.rim_base_mix,|p|p.rim_base_mix));
                gl.uniform_1_f32(u("rimMasked"),bit(params.is_some_and(|p|p.rim_masked)&&t.additive_matcap.mask.is_some()));
                gl.uniform_3_f32(u("rimDepth"),params.map_or(0.,|p|p.rim_width*3.2),params.map_or(0.,|p|p.rim_bias),params.map_or(0.,|p|p.rim_spread));
                gl.uniform_2_f32(u("shadowHSV"),params.map_or(1.,|p|p.shadow_strength),params.map_or(0.2,|p|p.saturation));
                let face=&skin.face_shadow;
                gl.uniform_4_f32(u("faceParams"),face.offset,face.threshold,face.softness,if face.texture.is_some(){face.strength}else{0.});
                gl.uniform_1_i32(u("faceReplace"),i32::from(face.replace_geometry));
                let a=&t.additive_matcap;let s=&t.shadow_matcap;let c=&t.alpha_matcap;
                let strength=|layer:&Layer|if layer.texture.is_some(){layer.intensity}else{0.};
                gl.uniform_4_f32(u("addStyle"),strength(a),a.base_mix,a.bright_cutoff,bit(a.invert_mask&&a.mask.is_some()));
                gl.uniform_2_f32(u("maskRange"),a.mask_range[0],a.mask_range[1]);
                gl.uniform_4_f32(u("capStyle"),strength(s),bit(s.invert_mask&&s.mask.is_some()),strength(c),bit(c.invert_mask&&c.mask.is_some()));
                vec3("addTint",a.tint);vec3("alphaTint",c.tint);
                gl.draw_arrays(glow::TRIANGLES,range.start,range.count);
            }
        }
        for i in 0..16{gl.bind_sampler(i,None);}
        if let (Some(post),Some(frame))=(&self.post,post_frame){post.finish(gl,frame,style.bloom);}
        gl.active_texture(glow::TEXTURE0);gl.depth_mask(true);gl.disable(glow::DEPTH_TEST);gl.disable(glow::CULL_FACE);
        gl.cull_face(glow::BACK);gl.enable(glow::BLEND);gl.bind_vertex_array(None);gl.use_program(None);
    }
}
