use eframe::egui::Color32;
use glam::{Vec2, Vec3};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, path::Path};

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Toon {
    shadow_color: [f32; 3],
    threshold: f32,
    softness: f32,
    skin: Option<SkinDiffuse>,
}
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SkinDiffuse {
    scatter_color: [f32; 3],
    diffusion: f32,
}
impl Default for Toon {
    fn default() -> Self {
        Self {
            shadow_color: [0.68, 0.7, 0.76],
            threshold: 0.42,
            softness: 0.16,
            skin: None,
        }
    }
}
#[derive(Clone, Copy, Default)]
pub(super) struct Sample {
    pub index: usize,
    pub spec: Vec3,
    pub ao: f32,
    pub power: f32,
    min_half_dot: f32,
    pub toon: Option<Toon>,
    pub unlit: bool,
}
#[derive(Clone, Copy)]
pub(super) struct FacePaint {
    pub part: u32,
    pub triangle: u32,
    pub normal: Vec3,
    pub blend: Option<[Vec3; 3]>,
}
pub(super) struct MaterialSet {
    pub samples: std::sync::Arc<[Sample]>,
    pub masks: std::sync::Arc<[Option<super::scene::Surface>]>,
    pub mask_texture: Option<(usize, Option<eframe::egui::TextureId>)>,
}
impl Sample {
    pub fn shade(self, base: Color32, n: Vec3, light: Vec3, half: Vec3) -> (Color32, [u8; 3]) {
        if self.unlit {
            return (base, [0; 3]);
        }
        let signed = n.dot(light);
        let d = signed.max(0.);
        let diffuse = if let Some(toon) = self.toon {
            let t = if toon.softness <= 0. {
                f32::from(signed >= toon.threshold)
            } else {
                ((signed - toon.threshold) / toon.softness + 0.5).clamp(0., 1.)
            };
            let diffuse = (Vec3::from(toon.shadow_color) * self.ao)
                .lerp(Vec3::splat(0.69 * self.ao + 0.31), t * t * (3. - 2. * t));
            if let Some(skin) = toon.skin {
                let diffusion = skin.diffusion.clamp(0., 1.);
                diffuse + Vec3::from(skin.scatter_color)
                    * (diffusion * (1. - d) * (0.25 + signed).clamp(0., 0.5) * 0.4)
            } else {
                diffuse
            }
        } else {
            Vec3::splat(0.69 * self.ao + 0.31 * d)
        };
        let rgb = Vec3::new(base.r() as f32, base.g() as f32, base.b() as f32) * diffuse;
        let h = n.dot(half);
        let shine = if d > 0. && h > self.min_half_dot {
            self.spec * (0.26 * d * h.powf(self.power) * base.a() as f32)
        } else {
            Vec3::ZERO
        };
        (
            Color32::from_rgba_premultiplied(rgb.x as u8, rgb.y as u8, rgb.z as u8, base.a()),
            shine.to_array().map(|v| v.round() as u8),
        )
    }
}
fn unit(value: f32) -> bool {
    (0.0..=1.0).contains(&value)
}
pub(super) fn ani_lace(name: Option<&str>) -> bool {
    name.is_some_and(|n| n.starts_with("Ani_Cloth_outfit_02"))
}

pub(super) fn ani_face(name: Option<&str>) -> bool {
    name.is_some_and(|n| n == "Ani_Face" || n.starts_with("Ani_Face ("))
}

pub(super) fn gray(rgb: [f32; 3]) -> [f32; 3] {
    [Vec3::from(rgb).dot(Vec3::new(0.299, 0.587, 0.114)); 3]
}
fn srgb(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
type Maps = HashMap<usize, image::RgbaImage>;
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Transform {
    tex_coord: Option<u32>,
    offset: Option<[f32; 2]>,
    scale: Option<[f32; 2]>,
    rotation: f32,
}

pub(super) struct Map {
    image: usize,
    pub(super) uv: Vec<Vec2>,
    wrap: [gltf::texture::WrappingMode; 2],
    nearest: bool,
}
impl Map {
    pub(super) fn load(
        info: &Value,
        doc: &gltf::Document,
        p: &gltf::Primitive,
        buffers: &[Vec<u8>],
        dir: &Path,
        cache: &mut Maps,
        budget: &mut usize,
    ) -> Result<Option<Self>, String> {
        if info.is_null() {
            return Ok(None);
        }
        let idx = info["index"]
            .as_u64()
            .ok_or("Нет индекса карты материала")?;
        let tex = doc
            .textures()
            .nth(idx as usize)
            .ok_or("Некорректный индекс карты материала")?;
        let image = tex.source().index();
        if let std::collections::hash_map::Entry::Vacant(entry) = cache.entry(image) {
            entry.insert(super::rig::decode_image(
                tex.source(),
                dir,
                buffers,
                budget,
            )?);
        }
        let transform: Transform = match info.pointer("/extensions/KHR_texture_transform") {
            Some(t) => serde_json::from_value(t.clone())
                .map_err(|_| "Неверное преобразование UV материала")?,
            None => Default::default(),
        };
        let set = transform
            .tex_coord
            .or_else(|| {
                info["texCoord"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
            })
            .unwrap_or(0);
        let read = p.reader(|b| Some(buffers[b.index()].as_slice()));
        let coords = read
            .read_tex_coords(set)
            .ok_or("Нет TEXCOORD для карты материала")?;
        let scale = Vec2::from(transform.scale.unwrap_or([1., 1.]));
        let off = Vec2::from(transform.offset.unwrap_or([0., 0.]));
        let rot = Vec2::from_angle(transform.rotation);
        let uv: Vec<_> = coords
            .into_f32()
            .map(|v| off + rot.rotate(Vec2::from(v) * scale))
            .collect();
        if uv.iter().any(|v| !v.is_finite()) {
            return Err("Нечисловой UV карты материала".into());
        }
        let sampler = tex.sampler();
        Ok(Some(Self {
            image,
            uv,
            wrap: [sampler.wrap_s(), sampler.wrap_t()],
            nearest: sampler.mag_filter() == Some(gltf::texture::MagFilter::Nearest),
        }))
    }
    fn point(&self, ids: &[u32], maps: &Maps, color: bool) -> Result<[f32; 4], String> {
        let mut uv = Vec2::ZERO;
        for &i in ids {
            uv += *self
                .uv
                .get(i as usize)
                .ok_or("Некорректный UV карты материала")?
                / 3.;
        }
        let img = &maps[&self.image];
        use gltf::texture::WrappingMode::*;
        let pos = |v: f32, n: u32, wrap| {
            let f = match wrap {
                ClampToEdge => v.clamp(0., 1.),
                Repeat => v.rem_euclid(1.),
                MirroredRepeat => 1. - (v.rem_euclid(2.) - 1.).abs(),
            };
            f * n as f32 - 0.5
        };
        let x = pos(uv.x, img.width(), self.wrap[0]);
        let y = pos(uv.y, img.height(), self.wrap[1]);
        let index = |v: i32, n: u32, wrap| match wrap {
            ClampToEdge => v.clamp(0, n as i32 - 1) as u32,
            Repeat => v.rem_euclid(n as i32) as u32,
            MirroredRepeat => {
                let k = v.rem_euclid(2 * n as i32) as u32;
                k.min(2 * n - 1 - k)
            }
        };
        let pixel = |x: i32, y: i32| {
            let c = img
                .get_pixel(
                    index(x, img.width(), self.wrap[0]),
                    index(y, img.height(), self.wrap[1]),
                )
                .0;
            std::array::from_fn::<_, 4, _>(|i| {
                let v = c[i] as f32 / 255.;
                if color && i < 3 {
                    srgb(v)
                } else {
                    v
                }
            })
        };
        if self.nearest {
            return Ok(pixel((x + 0.5).floor() as i32, (y + 0.5).floor() as i32));
        }
        let (ix, iy) = (x.floor() as i32, y.floor() as i32);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let values = [
            (pixel(ix, iy), (1. - fx) * (1. - fy)),
            (pixel(ix + 1, iy), fx * (1. - fy)),
            (pixel(ix, iy + 1), (1. - fx) * fy),
            (pixel(ix + 1, iy + 1), fx * fy),
        ];
        Ok(std::array::from_fn(|i| {
            values.iter().map(|(p, w)| p[i] * w).sum()
        }))
    }
}
pub(super) fn load(
    doc: &gltf::Document,
    p: &gltf::Primitive,
    indices: &[u32],
    buffers: &[Vec<u8>],
    dir: &Path,
    cache: &mut Maps,
    budget: &mut usize,
) -> Result<Vec<Sample>, String> {
    let mat = p.material();
    let Some(i) = mat.index() else {
        return Ok(vec![]);
    };
    if mat.unlit() {
        return Ok(vec![
            Sample {
                index: i,
                unlit: true,
                ..Default::default()
            };
            indices.len() / 3
        ]);
    }
    let json = serde_json::to_value(&doc.as_json().materials[i]).map_err(|e| e.to_string())?;
    let mut toon: Option<Toon> = json
        .pointer("/extras/openanimates/toon")
        .map(|s| serde_json::from_value(s.clone()))
        .transpose()
        .map_err(|_| "Некорректные параметры toon")?;
    let spec = mat.specular();
    let occ = mat.occlusion_texture();
    if spec.is_none() && occ.is_none() && toon.is_none() {
        return Ok(vec![]);
    }
    if toon.is_some_and(|t| {
        !t.shadow_color
            .into_iter()
            .chain([t.threshold, t.softness])
            .all(unit)
            || t.skin.is_some_and(|skin| !skin.scatter_color.into_iter().chain([skin.diffusion]).all(unit))
    }) {
        return Err("Параметры toon должны быть 0..1".into());
    }
    let lace = ani_lace(mat.name());
    if let Some(toon) = &mut toon {
        if lace {
            toon.shadow_color = gray(toon.shadow_color);
        } else if ani_face(mat.name()) && toon.skin.is_some() {
            toon.shadow_color = [1., 0.86, 0.81];
        }
    }
    let sj = &json["extensions"]["KHR_materials_specular"];
    let strength = occ.map_or(0., |o| o.strength());
    let weight = spec.as_ref().map_or(0., |s| s.specular_factor());
    let tint = spec.as_ref().map_or([1.; 3], |s| s.specular_color_factor());
    let rough = mat.pbr_metallic_roughness().roughness_factor();
    if !tint.into_iter().chain([weight, rough, strength]).all(unit) {
        return Err("Параметры материала должны быть 0..1".into());
    }
    let mut map = |info: &Value| Map::load(info, doc, p, buffers, dir, cache, budget);
    let ao = map(&json["occlusionTexture"])?;
    let specmap = map(&sj["specularTexture"])?;
    let colormap = map(&sj["specularColorTexture"])?;
    let mut faces = Vec::with_capacity(indices.len() / 3);
    for ids in indices.chunks_exact(3) {
        let get = |m: &Option<Map>, color| {
            m.as_ref()
                .map_or(Ok([1.; 4]), |m| m.point(ids, cache, color))
        };
        let c = get(&colormap, true)?;
        let mut spec =
            Vec3::from(tint) * Vec3::new(c[0], c[1], c[2]) * (weight * get(&specmap, false)?[3]);
        if lace {
            spec = Vec3::from(gray(spec.to_array()));
        }
        let power = 2. + 126. * (1. - rough).powi(2);
        // Bound the brightest possible 8-bit result with alpha=255 and N·L=1.
        let peak = 0.26 * 255. * spec.max_element();
        let min_half_dot = if peak <= 0.49 {
            f32::INFINITY
        } else {
            (0.49 / peak).powf(power.recip())
        };
        faces.push(Sample {
            index: i,
            ao: 1. + strength * (get(&ao, false)?[0] - 1.),
            spec,
            power,
            min_half_dot,
            toon,
            unlit: false,
        });
    }
    Ok(faces)
}
