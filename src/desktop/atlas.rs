use super::{egui, Pos2, Rig, Surface};
use egui::{Color32, TextureId, TextureOptions, TextureWrapMode as Wrap};

const PAGE_BYTES: usize = 104 * 1024 * 1024;
const TOTAL_BYTES: usize = 192 * 1024 * 1024;
const PIXEL_BYTES: usize = std::mem::size_of::<Color32>();
#[derive(Default, serde::Serialize)]
pub(in crate::ui) struct AtlasReport {
    pages: Vec<([usize; 2], usize)>,
    page_bytes: usize,
    source_bytes: usize,
    probes: usize,
    max_channel_error: f32,
}

struct Page {
    filter: TextureOptions,
    x: usize,
    y: usize,
    row: usize,
    size: [usize; 2],
    items: Vec<(usize, [usize; 2])>,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_axis_gutters_and_tile_translation_preserve_bilinear_samples() {
        let modes = [Wrap::ClampToEdge, Wrap::Repeat, Wrap::MirroredRepeat];
        for s in modes {
            for t in modes {
                let mut img = egui::ColorImage::new([5, 3], Color32::BLACK);
                for (i, p) in img.pixels.iter_mut().enumerate() {
                    *p = Color32::from_rgb((i * 13) as u8, (i * 9) as u8, (255 - i * 7) as u8);
                }
                let tex = super::super::Texture {
                    size: [5, 3],
                    coverage: None,
                    pixels: Some(img),
                    handle: None,
                    options: TextureOptions {
                        wrap_mode: s,
                        ..TextureOptions::LINEAR
                    },
                    wrap_t: t,
                };
                let page = Page {
                    filter: TextureOptions::LINEAR,
                    x: 0,
                    y: 0,
                    row: 0,
                    size: [13, 11],
                    items: vec![(0, [4, 4])],
                };
                let textures = [tex];
                let actual = fill_image(&page, &textures);
                let src = textures[0].pixels.as_ref().unwrap();
                let left = if s == Wrap::Repeat { 4 } else { 0 };
                let top = if t == Wrap::Repeat { 2 } else { 0 };
                assert_eq!(actual.pixels[3 * 13 + 3], src.pixels[top * 5 + left]);
                assert_eq!(actual.pixels[4 * 13 + 4], src.pixels[0]);
                let mut report = AtlasReport::default();
                verify_page(&page, &textures, &actual, &mut report);
                assert_eq!(report.probes, 81);
                assert!(
                    report.max_channel_error < 0.001,
                    "{s:?} {t:?}: {}",
                    report.max_channel_error
                );
            }
        }
        assert!(local([0.8, 1.2, 0.9], Wrap::Repeat).is_none());
        assert!(local([-0.2, 0.2, 0.1], Wrap::ClampToEdge).is_none());
        assert_eq!(
            local([-0.875, -0.5, -0.25], Wrap::MirroredRepeat),
            Some([0.875, 0.5, 0.25])
        );
    }
    #[test]
    fn six_padded_2k_tiles_fit_and_large_pages_stay_bounded() {
        let mut p = Page {
            filter: TextureOptions::LINEAR,
            x: 0,
            y: 2,
            row: 0,
            size: [2, 2],
            items: vec![],
        };
        for _ in 0..6 {
            assert!(p.place(8192, 2050, 2050).is_some());
        }
        assert!(p.place(8192, 4098, 4098).is_none());
        assert!(p.size[0] * p.size[1] * PIXEL_BYTES <= PAGE_BYTES);
    }
}
impl Page {
    fn place(&mut self, side: usize, w: usize, h: usize) -> Option<[usize; 2]> {
        let (x, y, row) = if self.x + w > side {
            (0, self.y + self.row, 0)
        } else {
            (self.x, self.y, self.row)
        };
        if y + h > side
            || self.size[0].max(x + w) * self.size[1].max(y + h) > PAGE_BYTES / PIXEL_BYTES
        {
            return None;
        }
        self.x = x + w;
        self.y = y;
        self.row = row.max(h);
        self.size = [self.size[0].max(x + w), self.size[1].max(y + h)];
        Some([x + 1, y + 1])
    }
}
fn fill_image(page: &Page, textures: &[super::Texture]) -> egui::ColorImage {
    let [w, h] = page.size;
    let mut image = egui::ColorImage::new([w, h], Color32::TRANSPARENT);
    for y in 0..2 {
        image.pixels[y * w..y * w + 2].fill(Color32::WHITE);
    }
    for &(index, [x, y]) in &page.items {
        let tex = &textures[index];
        let img = tex.pixels.as_ref().unwrap();
        let [iw, ih] = img.size;
        for yy in 0..ih + 2 {
            let from = wrapped(yy as isize - 1, ih, tex.wrap_t) * iw;
            let to = (y - 1 + yy) * w + x;
            image.pixels[to..to + iw].copy_from_slice(&img.pixels[from..from + iw]);
            image.pixels[to - 1] = img.pixels[from + wrapped(-1, iw, tex.options.wrap_mode)];
            image.pixels[to + iw] =
                img.pixels[from + wrapped(iw as isize, iw, tex.options.wrap_mode)];
        }
    }
    image
}
fn linear(image: &egui::ColorImage, uv: [f32; 2], wrap: [Wrap; 2]) -> [f32; 4] {
    let [w, h] = image.size;
    let [x, y] = [uv[0] * w as f32 - 0.5, uv[1] * h as f32 - 0.5];
    let mut out = [0.; 4];
    for (yy, wy) in [
        (y.floor(), 1. - (y - y.floor())),
        (y.floor() + 1., y - y.floor()),
    ] {
        for (xx, wx) in [
            (x.floor(), 1. - (x - x.floor())),
            (x.floor() + 1., x - x.floor()),
        ] {
            let px = image.pixels
                [wrapped(yy as isize, h, wrap[1]) * w + wrapped(xx as isize, w, wrap[0])]
            .to_array();
            for c in 0..4 {
                out[c] += px[c] as f32 * wx * wy;
            }
        }
    }
    out
}
fn verify_page(
    page: &Page,
    textures: &[super::Texture],
    page_image: &egui::ColorImage,
    report: &mut AtlasReport,
) {
    for &(i, [ox, oy]) in &page.items {
        let tex = &textures[i];
        let img = tex.pixels.as_ref().unwrap();
        let [w, h] = img.size;
        let wrap = [tex.options.wrap_mode, tex.wrap_t];
        let probes = |n: usize| {
            let half = 0.5 / n as f32;
            [
                -1. - half,
                -half,
                0.,
                half,
                0.327,
                1. - half,
                1.,
                1. + half,
                1.8125,
            ]
        };
        for u in probes(w) {
            for v in probes(h) {
                let [a, b] = [
                    local([u; 3], wrap[0]).unwrap()[0],
                    local([v; 3], wrap[1]).unwrap()[0],
                ];
                let pos = [
                    (ox as f32 + a * w as f32) / page.size[0] as f32,
                    (oy as f32 + b * h as f32) / page.size[1] as f32,
                ];
                let actual = linear(page_image, pos, [Wrap::ClampToEdge; 2]);
                for (refc, c) in linear(img, [u, v], wrap).into_iter().zip(actual) {
                    report.max_channel_error = report.max_channel_error.max((refc - c).abs());
                }
                report.probes += 1;
            }
        }
    }
}
fn wrapped(i: isize, n: usize, wrap: Wrap) -> usize {
    let n = n as isize;
    (match wrap {
        Wrap::ClampToEdge => i.clamp(0, n - 1),
        Wrap::Repeat => i.rem_euclid(n),
        Wrap::MirroredRepeat => {
            let i = i.rem_euclid(2 * n);
            i.min(2 * n - 1 - i)
        }
    }) as usize
}
fn local(values: [f32; 3], wrap: Wrap) -> Option<[f32; 3]> {
    let lo = values.into_iter().fold(f32::INFINITY, f32::min);
    let hi = values.into_iter().fold(f32::NEG_INFINITY, f32::max);
    if lo >= 0. && hi <= 1. {
        return Some(values);
    }
    if wrap == Wrap::ClampToEdge {
        return if hi <= 0. {
            Some([0.; 3])
        } else if lo >= 1. {
            Some([1.; 3])
        } else {
            None
        };
    }
    let tile = lo.floor();
    if hi > tile + 1. || tile.abs() > 1_000_000. {
        return None;
    }
    Some(values.map(|v| {
        if wrap == Wrap::MirroredRepeat && tile as i32 % 2 != 0 {
            1. - (v - tile)
        } else {
            v - tile
        }
    }))
}
impl Rig {
    pub(in crate::ui) fn prepare_atlas(
        &mut self,
        ctx: Option<&egui::Context>,
        limit: usize,
        verify: bool,
    ) -> AtlasReport {
        let mut report = AtlasReport::default();
        let side = limit.min(8192);
        let mut textures: Vec<_> = self
            .textures
            .iter()
            .enumerate()
            .filter_map(|(i, t)| Some((i, t.pixels.as_ref()?.size)))
            .collect();
        report.source_bytes = textures
            .iter()
            .map(|(_, s)| s[0] * s[1] * PIXEL_BYTES)
            .sum();
        textures.sort_by_key(|(_, s)| std::cmp::Reverse((s[1], s[0])));
        let mut pages = Vec::<Page>::new();
        for (index, [w, h]) in textures {
            if w + 2 > side || h + 4 > side {
                continue;
            }
            let filter = TextureOptions {
                wrap_mode: Wrap::ClampToEdge,
                ..self.textures[index].options
            };
            let placed = pages.iter_mut().filter(|p| p.filter == filter).any(|p| {
                if let Some(pos) = p.place(side, w + 2, h + 2) {
                    p.items.push((index, pos));
                    true
                } else {
                    false
                }
            });
            if !placed {
                let mut page = Page {
                    filter,
                    x: 0,
                    y: 2,
                    row: 0,
                    size: [2, 2],
                    items: vec![],
                };
                if let Some(at) = page.place(side, w + 2, h + 2) {
                    page.items.push((index, at));
                    pages.push(page);
                }
            }
        }
        let mut mapping = vec![None; self.textures.len()];
        let mut white = None;
        let mut budget = TOTAL_BYTES;
        for (page_num, page) in pages.into_iter().enumerate() {
            let [w, h] = page.size;
            let bytes = w * h * PIXEL_BYTES;
            if bytes > budget {
                continue;
            }
            budget -= bytes;
            report.page_bytes += bytes;
            report.pages.push((page.size, page.items.len()));
            let image = (ctx.is_some() || verify).then(|| fill_image(&page, &self.textures));
            if verify {
                verify_page(&page, &self.textures, image.as_ref().unwrap(), &mut report);
            }
            let id = if let Some(ctx) = ctx {
                self.pages.push(ctx.load_texture(
                    format!("glTF atlas {page_num}"),
                    image.unwrap(),
                    page.filter,
                ));
                self.pages.last().unwrap().id()
            } else {
                TextureId::Managed(1 + self.textures.len() as u64 + page_num as u64)
            };
            white.get_or_insert(Surface {
                gloss: [0; 3],
                source: 0,
                texture: Some(id),
                uv: [egui::pos2(0.5 / w as f32, 0.5 / h as f32); 3],
            });
            for (i, at) in page.items {
                mapping[i] = Some((id, at, page.size));
            }
        }
        for part in &mut self.parts {
            let remap = |index: Option<usize>| {
                let Some(i) = index else {
                    return white.map_or_else(Vec::new, |w| vec![Some(w); part.indices.len() / 3]);
                };
                let Some((id, [x, y], [w, h])) = mapping[i] else {
                    return vec![];
                };
                let tex = &self.textures[i];
                let [iw, ih] = tex.pixels.as_ref().unwrap().size;
                part.indices
                    .chunks_exact(3)
                    .map(|ids| {
                        let uv = [ids[0], ids[1], ids[2]].map(|n| part.uv[n as usize]);
                        let u = local(uv.map(|p| p.x), tex.options.wrap_mode)?;
                        let v = local(uv.map(|p| p.y), tex.wrap_t)?;
                        Some(Surface {
                            gloss: [0; 3],
                            source: i,
                            texture: Some(id),
                            uv: std::array::from_fn(|j| {
                                Pos2::new(
                                    (x as f32 + u[j] * iw as f32) / w as f32,
                                    (y as f32 + v[j] * ih as f32) / h as f32,
                                )
                            }),
                        })
                    })
                    .collect()
            };
            part.atlas = remap(part.texture);
            if part.lighting.iter().any(|s| s.spec.max_element() > 0.) {
                part.gloss_atlas = remap(part.gloss_mask).into();
            }
        }
        self.single_page = white.and_then(|s| s.texture).filter(|id| {
            let all = |v: &[Option<Surface>], len| {
                v.len() == len && v.iter().all(|s| s.is_some_and(|s| s.texture == Some(*id)))
            };
            self.parts.iter().all(|p| {
                all(&p.atlas, p.indices.len() / 3)
                    && (p.gloss_atlas.is_empty()
                        && p.lighting.iter().all(|s| s.spec == glam::Vec3::ZERO)
                        || all(&p.gloss_atlas, p.indices.len() / 3))
            })
        });
        report
    }
}
