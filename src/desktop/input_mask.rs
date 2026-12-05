use super::{
    rig::Rig,
    scene::{Model, Projected, View},
};
use eframe::egui::{self, pos2, Pos2, Rect, TextureFilter, TextureWrapMode};
use std::{path::Path, sync::Arc};

/// CPU materials need a coverage bit; the GL path filters original alpha before applying its cutoff.
pub(super) struct Coverage {
    size: [usize; 2],
    bits: Vec<u64>,
    sampled: Option<(Vec<u8>,f32)>,
    wrap: [TextureWrapMode; 2],
    filter: TextureFilter,
}
impl Coverage {
    pub fn new(
        size: [usize; 2],
        rgba: &[u8],
        wrap: [TextureWrapMode; 2],
        filter: TextureFilter,
    ) -> Option<Self> {
        if rgba.chunks_exact(4).all(|p| p[3] != 0) {
            return None;
        }
        let mut bits = vec![0; (size[0] * size[1]).div_ceil(64)];
        for (i, p) in rgba.chunks_exact(4).enumerate() {
            bits[i / 64] |= u64::from(p[3] != 0) << (i % 64);
        }
        Some(Self {
            size,
            bits,
            sampled:None,
            wrap,
            filter,
        })
    }
    pub fn fragment(size:[usize;2],rgba:&[u8],wrap:[TextureWrapMode;2],filter:TextureFilter,mode:gltf::material::AlphaMode,factor:f32,cutoff:f32)->Option<Self>{
        let threshold=match mode {
            gltf::material::AlphaMode::Opaque=>return None,
            gltf::material::AlphaMode::Mask if cutoff<=0.=>return None,
            gltf::material::AlphaMode::Mask=>if factor>0.{255.*cutoff/factor}else{f32::INFINITY},
            gltf::material::AlphaMode::Blend=>if factor>0.{f32::MIN_POSITIVE}else{f32::INFINITY},
        };
        if rgba.chunks_exact(4).all(|p|p[3] as f32>=threshold){return None;}
        Some(Self{size,wrap,filter,bits:Vec::new(),sampled:Some((rgba.chunks_exact(4).map(|p|p[3]).collect(),threshold))})
    }
    fn index(&self, x: i64, y: i64, original: bool) -> usize {
        let coord = |v: i64, i: usize| {
            let n = self.size[i] as i64;
            (match self.wrap[if original { 0 } else { i }] {
                TextureWrapMode::ClampToEdge => v.clamp(0, n - 1),
                TextureWrapMode::Repeat => v.rem_euclid(n),
                TextureWrapMode::MirroredRepeat => {
                    let m = v.rem_euclid(2 * n);
                    m.min(2 * n - 1 - m)
                }
            }) as usize
        };
        coord(y, 1) * self.size[0] + coord(x, 0)
    }
    fn occupied(&self,x:i64,y:i64,original:bool)->bool{
        let i=self.index(x,y,original);
        self.bits[i / 64] & (1 << (i % 64)) != 0
    }
    fn visible(&self, uv: Pos2, original: bool) -> bool {
        let u = uv.x * self.size[0] as f32;
        let v = uv.y * self.size[1] as f32;
        if let Some((alpha,threshold))=&self.sampled{
            let get=|x,y|alpha[self.index(x,y,false)] as f32;
            let value=if self.filter==TextureFilter::Nearest{get(u.floor() as i64,v.floor() as i64)}else{
                let (u,v)=(u-0.5,v-0.5);
                let (x,y)=(u.floor() as i64,v.floor() as i64);
                let (nx,ny)=(x.saturating_add(1),y.saturating_add(1));
                let lerp=|a:f32,b:f32,t:f32|a*(1.-t)+b*t;
                lerp(lerp(get(x,y),get(nx,y),u-u.floor()),lerp(get(x,ny),get(nx,ny),u-u.floor()),v-v.floor())
            };
            return value>=*threshold;
        }
        if self.filter == TextureFilter::Nearest {
            return self.occupied(u.floor() as i64, v.floor() as i64, original);
        }
        let (u, v) = (u - 0.5, v - 0.5);
        let (x, y) = (u.floor() as i64, v.floor() as i64);
        self.occupied(x, y, original)
            || (u > u.floor() && self.occupied(x.saturating_add(1), y, original))
            || (v > v.floor()
                && (self.occupied(x, y.saturating_add(1), original)
                    || (u > u.floor()
                        && self.occupied(x.saturating_add(1), y.saturating_add(1), original))))
    }
}

// Sample once per logical point on ordinary windows. Bound work on oversized displays.
struct Grid {
    screen: Rect,
    step: f32,
    w: usize,
    h: usize,
    stride: usize,
    words: Vec<u64>,
}
impl Grid {
    fn new(screen: Rect) -> Self {
        Self::with_min_step(screen, 1.)
    }
    fn with_min_step(screen: Rect, min_step: f32) -> Self {
        let step = (screen.width().max(screen.height()) / 1600.).ceil().max(min_step);
        let w = (screen.width() / step).ceil() as usize;
        let h = (screen.height() / step).ceil() as usize;
        let stride = w.div_ceil(64);
        Self {
            screen,
            step,
            w,
            h,
            stride,
            words: vec![0; stride * h],
        }
    }
    fn triangle(&mut self, points: [Pos2; 3], tex: Option<(&Coverage, [Pos2; 3], bool)>) {
        let [a, b, c] = points.map(|p| (p - self.screen.min) / self.step);
        let cross = |a: egui::Vec2, b: egui::Vec2| a.x * b.y - a.y * b.x;
        let ab = b - a;
        let ac = c - a;
        let det = cross(ab, ac);
        if det.abs() < f32::EPSILON {
            return;
        }
        let lo = a.min(b).min(c) - egui::vec2(0.5, 0.5);
        let hi = a.max(b).max(c) - egui::vec2(0.5, 0.5);
        let start = [lo.x.ceil().max(0.) as usize, lo.y.ceil().max(0.) as usize];
        let end = [
            (hi.x.floor() + 1.).clamp(0., self.w as f32) as usize,
            (hi.y.floor() + 1.).clamp(0., self.h as f32) as usize,
        ];
        if start[0] >= end[0] || start[1] >= end[1] {
            return;
        }
        let weights = |x: usize, y: usize| {
            let ap = egui::vec2(x as f32 + 0.5, y as f32 + 0.5) - a;
            let s = cross(ap, ac) / det;
            let t = cross(ab, ap) / det;
            (s >= 0. && t >= 0. && s + t <= 1.).then_some((s, t))
        };
        for y in start[1]..end[1] {
            let row = &mut self.words[y * self.stride..(y + 1) * self.stride];
            let (mut left, mut right) = (start[0], end[0]);
            let mask =
                |l: usize, r: usize| (u64::MAX << (l % 64)) & (u64::MAX >> (63 - (r - 1) % 64));
            if left / 64 == (right - 1) / 64 && !row[left / 64] & mask(left, right) == 0 {
                continue;
            }
            let span = right - left >= 8;
            if span {
                let py = y as f32 + 0.5;
                let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
                for (p, q) in [(a, b), (b, c), (c, a)] {
                    if py < p.y.min(q.y) || py > p.y.max(q.y) || p.y == q.y {
                        continue;
                    }
                    let x = p.x + (py - p.y) * (q.x - p.x) / (q.y - p.y);
                    lo = lo.min(x);
                    hi = hi.max(x);
                }
                // Extend by one sample at both ends, then apply the same edge rule as picking.
                left = left.max(((lo - 0.5).ceil() - 1.) as usize);
                right = right.min(((hi - 0.5).floor() + 2.) as usize);
                while left < right && weights(left, y).is_none() {
                    left += 1;
                }
                while left < right && weights(right - 1, y).is_none() {
                    right -= 1;
                }
            }
            let mut x = left;
            while x < right {
                let word = &mut row[x / 64];
                let stop = right.min((x / 64 + 1) * 64);
                let cover = mask(x, stop);
                if span && tex.is_none() {
                    *word |= cover;
                } else {
                    let mut missing = !*word & cover;
                    while missing != 0 {
                        let bit = missing.trailing_zeros() as usize;
                        if weights(x / 64 * 64 + bit, y).is_some_and(|(s, t)| {
                            tex.is_none_or(|(map, [p, q, r], original)| {
                                map.visible(p + (q - p) * s + (r - p) * t, original)
                            })
                        }) {
                            *word |= 1 << bit;
                        }
                        missing &= missing - 1;
                    }
                }
                x = stop;
            }
        }
    }
    fn rectangles(&self) -> Vec<Rect> {
        let mut result = Vec::<Rect>::new();
        let mut prev = Vec::<(usize, usize, usize)>::new();
        let mut next = Vec::new();
        for y in 0..self.h {
            let row = &self.words[y * self.stride..(y + 1) * self.stride];
            let mut x = 0;
            let mut j = 0;
            while x < self.w {
                let bits = row[x / 64] >> (x % 64);
                if bits & 1 == 0 {
                    x += (bits.trailing_zeros() as usize).min(64 - x % 64);
                    continue;
                }
                let lo = x;
                while x < self.w {
                    let n = (row[x / 64] >> (x % 64)).trailing_ones() as usize;
                    x += n;
                    if n == 0 || x % 64 != 0 {
                        break;
                    }
                }
                while j < prev.len() && prev[j].0 < lo {
                    j += 1;
                }
                let bottom =
                    (self.screen.top() + (y + 1) as f32 * self.step).min(self.screen.bottom());
                let idx = if let Some(&(_, _, i)) = prev.get(j).filter(|r| r.0 == lo && r.1 == x) {
                    result[i].max.y = bottom;
                    i
                } else {
                    result.push(Rect::from_min_max(
                        self.screen.min + egui::vec2(lo as f32, y as f32) * self.step,
                        pos2(
                            (self.screen.left() + x as f32 * self.step).min(self.screen.right()),
                            bottom,
                        ),
                    ));
                    result.len() - 1
                };
                next.push((lo, x, idx));
            }
            std::mem::swap(&mut prev, &mut next);
            next.clear();
        }
        result
    }
}
fn cutout<'a>(
    face: &Projected,
    model: &Model,
    coverage: impl Fn(usize) -> Option<&'a Coverage>,
) -> Option<(&'a Coverage, [Pos2; 3], bool)> {
    let index = face.4?.source;
    let surface = model.surfaces.get(index).copied().flatten()?;
    let map = coverage(surface.source)?;
    // Atlas gutters support each axis independently. Standalone egui textures use wrap_s on both.
    let original = model.fragment_faces.get(index).is_none()
        && model.draw_faces.get(index).is_none_or(Option::is_none);
    Some((map, surface.uv, original))
}
fn culled(face:&Projected, model:&Model)->bool {
    let Some(tag)=face.4.and_then(|s|model.fragment_faces.get(s.source)) else{return false};
    let [a,b,c]=face.1;
    !tag.double_sided && (b.x-a.x)*(c.y-a.y)>=(b.y-a.y)*(c.x-a.x)
}
pub(super) fn silhouette(
    screen: Rect,
    faces: &[Projected],
    model: &Model,
    rig: Option<&Rig>,
    censor: &[Rect],
) -> Arc<[Rect]> {
    let min_step = if faces.len() > 40_000 && screen.width().max(screen.height()) >= 800. {
        2.
    } else {
        1.
    };
    let mut grid = Grid::with_min_step(screen, min_step);
    for f in faces.iter().rev() {
        if f.2.a() == 0 || culled(f,model) {
            continue;
        }
        let tex = cutout(f, model, |i| rig?.coverage(i));
        grid.triangle(f.1, tex);
    }
    let mut rects = grid.rectangles();
    rects.extend(censor);
    rects.into()
}

#[cfg(test)]
fn visible_face<'a, 'b>(
    faces: &'a [Projected],
    model: &Model,
    coverage: impl Fn(usize) -> Option<&'b Coverage>,
    p: Pos2,
) -> Option<&'a Projected> {
    nearest_face(faces,model,coverage,p,glam::Vec3::Z).map(|(face,_)|face)
}
fn nearest_face<'a,'b>(
    faces:&'a [Projected],model:&Model,coverage:impl Fn(usize)->Option<&'b Coverage>,
    p:Pos2, eye:glam::Vec3,
)->Option<(&'a Projected,f32)> {
    let mut best=None;
    let mut hem=None;
    let mut best_solid_depth = f32::NEG_INFINITY;
    for face in faces.iter().rev() {
        let [a, b, c] = face.1;
        if face.2.a() == 0
            || p.x < a.x.min(b.x).min(c.x)
            || p.y < a.y.min(b.y).min(c.y)
            || p.x > a.x.max(b.x).max(c.x)
            || p.y > a.y.max(b.y).max(c.y)
            || culled(face,model)
        {
            continue;
        }
        let cross = |v: egui::Vec2, w: egui::Vec2| v.x * w.y - v.y * w.x;
        let ab = b - a;
        let ac = c - a;
        let det = cross(ab, ac);
        let s = cross(p - a, ac) / det;
        let t = cross(ab, p - a) / det;
        if !(s >= 0. && t >= 0. && s + t <= 1.) {
            continue;
        }
        if !cutout(face, model, &coverage).is_none_or(|(map, [p, q, r], original)| {
            map.visible(p + (q - p) * s + (r - p) * t, original)
        }){continue;}
        if let Some(surface)=face.4 {
            if let Some((nface, mask)) = model.nylon_faces.get(&surface.source)
                .and_then(|nf| model.nylon_masks.get(&nf.part).map(|m| (nf, m)))
            {
                let [p, q, r] = nface.mask_uv;
                let uv = p + (q - p) * s + (r - p) * t;
                if mask.cover(uv) < 128 {continue;}
            }
        }
        let depth=face.4.and_then(|surface|model.faces.get(surface.source)).map_or(face.0,|f|{
            let [a,b,c]=f.vertices;
            eye.dot(a+(b-a)*s+(c-a)*t)
        });
        let skin=face.4.and_then(|s|model.fragment_faces.get(s.source)).is_some_and(|f|f.skin);
        let depth=depth-if skin{super::surface_gl::SKIN_DEPTH_BIAS}else{0.};
        if matches!(face.3, Some(crate::Target::Hem(_))) && hem.is_none_or(|(_, old)| depth > old) {
            hem = Some((face, depth));
        }
        let passthrough = face.4.is_some_and(|s| model.grip_passthrough.contains(&s.source));
        if !passthrough && !matches!(face.3, Some(crate::Target::Hem(_))) && depth > best_solid_depth {
            best_solid_depth = depth;
        }
        if best.is_none_or(|(_,old)|depth>old){best=Some((face,depth));}
    }
    if let (Some((face, depth)), Some((edge, edge_depth))) = (best, hem) {
        if depth - edge_depth < 0.05
            && best_solid_depth <= edge_depth + 1e-4
            && face.4.is_some_and(|s| model.grip_passthrough.contains(&s.source))
        {
            return Some((edge, edge_depth));
        }
    }
    best
}
pub(super) fn pick(
    faces: &[Projected],
    model: &Model,
    rig: &Rig,
    cursor: Option<Pos2>,
    view:View,
) -> Option<Option<crate::Target>> {
    nearest_face(faces,model,|i|rig.coverage(i),cursor?,view.rot().inverse()*glam::Vec3::Z).map(|(f,_)|f.3)
}

pub(super) fn nylon_hit(
    faces: &[Projected], model: &Model, rig: &Rig, at: Pos2, view: View, dpi: f32,
    simulator: &super::nylon::Simulator,
) -> Option<(crate::Target, super::nylon::Hit)> {
    if model.nylon_faces.is_empty() {return None;}
    let eye=view.rot().inverse()*glam::Vec3::Z;
    let pick=|p|nearest_face(faces,model,|i|rig.coverage(i),p,eye);
    let direct=pick(at).map(|(face, _)| face);
    let info=|f:&Projected|f.4.and_then(|surface|model.nylon_faces.get(&surface.source).copied());
    if direct.and_then(|f|f.3).is_some_and(|t|!matches!(t,crate::Target::Stocking{..})) {
        return None;
    }
    const RING:[[f32;2];8]=[[1.,0.],[0.707,0.707],[0.,1.],[-0.707,0.707],
        [-1.,0.],[-0.707,-0.707],[0.,-1.],[0.707,-0.707]];
    let cross=|v:egui::Vec2,w:egui::Vec2|v.x*w.y-v.y*w.x;
    let barycentric = |point: Pos2, f: &Projected| {
        let [a,b,c] = f.1;
        let area = cross(b-a,c-a);
        if area.abs() < 1e-7 { return None; }
        let u = cross(point-a,c-a)/area;
        let v = cross(b-a,point-a)/area;
        Some(glam::Vec3::new(1.-u-v,u,v))
    };
    let (face,point,side)=if let Some(f)=direct.filter(|f|info(f).is_some()) {
        let part=info(f)?.part;
        let side=RING.into_iter().any(|[x,y]| {
            let p = at+egui::vec2(x,y)*(5./dpi);
            !faces.iter().any(|f| info(f).is_some_and(|f| f.part == part)
                && barycentric(p,f).is_some_and(|w|w.min_element()>=0.))
        });
        (f,at,side)
    } else {
        if direct.and_then(|f|f.4).is_some_and(|s| {
            model.fragment_faces.get(s.source).is_some_and(|f|!f.skin)
        }) {return None;}
        let (face,point)=[2.5,5.].into_iter().find_map(|radius| {
            RING.into_iter().filter_map(|[x,y]| {
                let p=at+egui::vec2(x,y)*(radius/dpi);
                let (f, z)=pick(p)?;
                info(f).map(|_|(f,p,z))
            }).max_by(|a,b|a.2.total_cmp(&b.2)).map(|(f,p,_)|(f,p))
        })?;
        (face,point,true)
    };
    let source=info(face)?;
    let [w,u,v]=barycentric(point,face)?.to_array();
    let [a,b,c]=model.faces[face.4?.source].vertices;
    let world=a*w+b*u+c*v;
    let [x,y,z]=source.bary;
    let mut hit = super::nylon::Hit {
        part:source.part,face:source.source,bary:x*w+y*u+z*v,world,side,lip:None,
    };
    if let Some((pose, mesh)) = model.nylon_pose.get(&source.part).zip(rig.nylon(source.part)) {
        hit.lip = simulator.lip(mesh, hit, pose, |p| {
            let p = view.rot() * p;
            let position = view.center + egui::vec2(p.x, -p.y) * view.scale;
            ((position-at)*dpi).length_sq()
        });
    }
    if point != at && hit.lip.is_none() && model.nylon_masks.contains_key(&source.part)
        && faces.iter().any(|f| info(f).is_some_and(|f| f.part == source.part)
            && barycentric(at, f).is_some_and(|w| w.min_element() >= 0.))
    {
        return None;
    }
    Some((face.3?,hit))
}

pub(super) fn native_rects(
    screen: Rect,
    body: &[Rect],
    ui: &[Rect],
    drag: bool,
    scale: f32,
) -> Vec<[i32; 4]> {
    let rects = if drag {
        std::slice::from_ref(&screen)
    } else {
        body
    };
    rects
        .iter()
        .chain(ui.iter().filter(|_| !drag))
        .filter_map(|r| {
            let r = r.intersect(screen);
            if !r.is_positive() {
                return None;
            }
            let a = (r.min - screen.min) * scale;
            let b = (r.max - screen.min) * scale;
            // Shared edges round identically, including fractional compositor scale factors.
            let [x, y, u, v] = [a.x, a.y, b.x, b.y].map(|n| n.round() as i32);
            (u > x && v > y).then_some([x, y, u - x, v - y])
        })
        .collect()
}

#[derive(Default)]
pub(super) struct RegionCache {
    last: Option<(Rect, Arc<[Rect]>, Vec<Rect>, bool, f32)>,
    rects: Vec<[i32; 4]>,
}
impl RegionCache {
    pub fn changed(
        &mut self,
        screen: Rect,
        body: &Arc<[Rect]>,
        ui: &[Rect],
        drag: bool,
        scale: f32,
    ) -> Option<&[[i32; 4]]> {
        if self.last.as_ref().is_some_and(|(r, b, z, d, s)| {
            *r == screen && *s == scale && *d == drag && (drag || (Arc::ptr_eq(b, body) && z == ui))
        }) {
            return None;
        }
        let next = native_rects(screen, body, ui, drag, scale);
        let first = self.last.is_none();
        self.last = Some((screen, body.clone(), ui.to_vec(), drag, scale));
        if !first && self.rects == next {
            return None;
        }
        self.rects = next;
        Some(&self.rects)
    }
}

pub(super) fn pull_stocking(state:&mut crate::Companion,target:crate::Target,distance:f32){
    let crate::Target::Stocking{left,row,col}=target else{return};
    if distance<=0.14 || state.torn(target){return;}
    let adjacent=[(row.saturating_sub(1),col),(row.saturating_add(1),col),(row,(col+15)%16),(row,(col+1)%16)];
    if !adjacent.iter().any(|&(row,col)|state.torn(crate::Target::Stocking{left,row,col})){
        let _=state.tear(target);
    }
}
pub fn inspect_input_mask(args: &[String]) -> Result<String, String> {
    const HELP:&str="inspect-input-mask MODEL|mannequin [--width N --height N --dpi N --zoom N --pose front|back --turn-to front|back --outfit 00..04 --clip N --time-ms N --hold left-hand,x,y,z --max-texture-side N --ui x,y,w,h --point x,y --fragment --pull x,y,dx,dy --drag]";
    let mut points = Vec::new();
    let mut gpu=false;
    let mut pull=None;
    let mut max_texture_side = 8192usize;
    let mut turn = None;
    let path = args.first().ok_or(HELP)?;
    let (mut w, mut h, mut dpi, mut zoom) = (440., 610., 1., 1.);
    let (mut drag, mut ui, mut state, mut clip, mut ms, mut hold) =
        (false, vec![], crate::Companion::default(), None, 0, None);
    let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or(HELP);
    let mut it = args[1..].iter();
    while let Some(k) = it.next() {
        if k=="--fragment" {gpu=true;continue;}
        if k == "--drag" {
            drag = true;
            continue;
        }
        let v = it.next().ok_or(HELP)?;
        match k.as_str() {
            "--pull"=>{
                let args=v.split(',').map(num).collect::<Result<Vec<_>,_>>()?;
                let [x,y,dx,dy]=args[..] else{return Err(HELP.into())};
                pull=Some((pos2(x,y),egui::vec2(dx,dy)));
                gpu=true;
            }
            "--width" => w = num(v)?,
            "--height" => h = num(v)?,
            "--dpi" => dpi = num(v)?,
            "--zoom" => zoom = num(v)?,
            "--clip" => clip = Some(v.parse::<usize>().map_err(|_| HELP)?),
            "--time-ms" => ms = v.parse::<u64>().map_err(|_| HELP)?,
            "--pose" => {
                state.pose = match v.as_str() {
                    "front" => crate::Pose::Front,
                    "back" => crate::Pose::Back,
                    _ => return Err(HELP.into()),
                }
            }
            "--outfit" => state.outfit = crate::Outfit::parse(v).ok_or(HELP)?,
            "--ui" => {
                let a = v.split(',').map(num).collect::<Result<Vec<_>, _>>()?;
                let [x, y, w, h] = a[..] else {
                    return Err(HELP.into());
                };
                ui.push(Rect::from_min_size(pos2(x, y), egui::vec2(w, h)));
            }
            "--point" => {
                let (x, y) = v.split_once(',').ok_or(HELP)?;
                points.push(pos2(num(x)?, num(y)?));
            }
            "--turn-to" => {
                turn = Some(match v.as_str() {
                    "front" => crate::Pose::Front,
                    "back" => crate::Pose::Back,
                    _ => return Err(HELP.into()),
                })
            }
            "--max-texture-side" => {
                max_texture_side = v.parse::<usize>().map_err(|_| HELP)?;
                if max_texture_side > 16384 {
                    return Err(HELP.into());
                }
            }
            "--hold" => {
                let a = v.split(',').collect::<Vec<_>>();
                let [name, x, y, z] = a[..] else {
                    return Err(HELP.into());
                };
                let t = match name {
                    "left-hand" => crate::Target::LeftHand,
                    "right-hand" => crate::Target::RightHand,
                    "left-foot" => crate::Target::LeftFoot,
                    "right-foot" => crate::Target::RightFoot,
                    _ => return Err(HELP.into()),
                };
                hold = Some((t, glam::vec3(num(x)?, num(y)?, num(z)?)));
            }
            _ => return Err(HELP.into()),
        }
    }
    if !(1. ..=8192.).contains(&w)
        || !(1. ..=8192.).contains(&h)
        || !(0.1..=8.).contains(&dpi)
        || !(0.1..=5.).contains(&zoom)
    {
        return Err(HELP.into());
    }
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(w, h));
    if let Some(to) = turn {
        state.turn_to(to);
    }
    state.advance(ms);
    let view = View::for_state(rect, zoom, &state);
    let mut resource = if path == "mannequin" {
        None
    } else {
        Some(super::Resource::open_for_window(Path::new(path),gpu)?)
    };
    if let Some(super::Resource::Animated(r)) = &mut resource {
        if !gpu{r.prepare_atlas(None, max_texture_side, false);}
    }
    let model;
    let (model, rig) = match &resource {
        Some(super::Resource::Animated(r)) => {
            if clip.is_some_and(|i| i >= r.clips.len()) {
                return Err("Индекс клипа вне диапазона".into());
            }
            model = r.frame_motion(clip.map(|i| (i, ms as f32 / 1000.)), &state, hold, None);
            (&model, Some(r))
        }
        Some(super::Resource::Static(m)) => (m, None),
        None => {
            model = Model::mannequin_motion(&state, hold, None);
            (&model, None)
        }
    };
    let faces = view.project(model);
    let probe_point=|model:&Model,faces:&[Projected],p|{
        let hit=nearest_face(faces,model,|i|rig?.coverage(i),p,view.rot().inverse()*glam::Vec3::Z);
        let idx=hit.and_then(|(f,_)|f.4).map(|s|s.source);
        let tag=idx.and_then(|i|model.fragment_faces.get(i));
        serde_json::json!({"face":idx,"target":hit.and_then(|(f,_)|f.3).map(|t|format!("{t:?}")),"skin":tag.is_some_and(|t|t.skin),"primitive":tag.map(|t|t.part),"triangles":model.faces.len()})
    };
    let mut pull_trace=None;
    if let Some((p,delta))=pull{
        let r=rig.ok_or("--pull требует импортированную модель")?;
        let hit=pick(&faces,model,r,Some(p),view);
        let before=probe_point(model,&faces,p);
        let mut simulator=super::nylon::Simulator::default();
        let clip=clip.map(|i|(i,ms as f32/1000.));
        let captured=nylon_hit(&faces,model,r,p,view,dpi,&simulator).and_then(|(target,hit)|{
            simulator.grab(r.nylon(hit.part)?,hit,view.world(p)).then_some(target)
        });
        if captured.is_some() {
            for step in 1..=24 {
                simulator.input(Some(view.world(p+delta*(f32::from(step as u8)/8.).min(1.))),16);
                r.frame_nylon(clip,&state,hold,None,Some(&mut simulator));
                if simulator.ruptured {break;}
            }
        }
        simulator.input(None,16);
        let mesh=r.frame_nylon(clip,&state,hold,None,Some(&mut simulator));
        let after=probe_point(&mesh,&view.project(&mesh),p);
        let torn=simulator.damaged();
        simulator.repair();
        let restored=r.frame_nylon(clip,&state,hold,None,Some(&mut simulator));
        pull_trace=Some(serde_json::json!({"before":before,"captured":captured.map(|t|format!("{t:?}")),"window_drag":captured.is_none()&&hit==Some(None)&&delta.length()>=6.,"torn":torn,"after_release":after,"after_repair":probe_point(&restored,&view.project(&restored),p)}));
    }
    let body = silhouette(rect, &faces, model, rig, &view.censor_rects(model));
    let points=points.iter().map(|&p|{
        let sample=nearest_face(&faces,model,|i|rig?.coverage(i),p,view.rot().inverse()*glam::Vec3::Z);
        let hit=sample.map(|(f,_)|f);
        let face=hit.and_then(|f|f.4.map(|s|s.source));
        let texture=face.and_then(|i|model.surfaces.get(i).copied().flatten().map(|s|s.source));
        serde_json::json!({"point":[p.x,p.y],"face":face,"texture":texture,"depth":sample.map(|(_,z)|z),"target":hit.and_then(|f|f.3).map(|t|format!("{t:?}"))})
    }).collect::<Vec<_>>();
    let shadow = view.shadow_mesh(model);
    let mut grid = Grid::new(rect);
    for t in shadow.indices.chunks_exact(3) {
        grid.triangle(
            [t[0], t[1], t[2]].map(|i| shadow.vertices[i as usize].pos),
            None,
        );
    }
    Ok(serde_json::json!({"width_points":w,"height_points":h,"pixels_per_point":dpi,"cell_points":grid.step,"turn":state.turn_fraction(),"stance":if clip.is_none(){state.back_stance()}else{0.},
        "pull":pull_trace,"body":native_rects(rect,&body,&[],false,dpi),"shadow":native_rects(rect,&grid.rectangles(),&[],false,dpi),
        "points":points,"input":native_rects(rect,&body,&ui,drag,dpi)}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn has(rects: &[[i32; 4]], x: i32, y: i32) -> bool {
        rects
            .iter()
            .any(|&[l, t, w, h]| x >= l && x < l + w && y >= t && y < t + h)
    }
    #[test]
    fn silhouettes_match_pixel_center_oracle_across_word_boundaries() {
        let screen = Rect::from_min_max(pos2(0., 0.), pos2(147., 81.));
        let mut grid = Grid::new(screen);
        let tris = [
            [pos2(-5.2, 10.4), pos2(141.8, 28.5), pos2(21., 47.5)],
            [pos2(127.1, 7.9), pos2(128.9, 62.1), pos2(138.6, 33.4)],
            [pos2(141.6, 15.1), pos2(44.1, 80.4), pos2(25.8, 65.3)],
            [pos2(66., 44.5), pos2(93., 44.5), pos2(70., 51.)],
        ];
        for tri in tris {
            grid.triangle(tri, None);
        }
        let rects = native_rects(screen, &grid.rectangles(), &[], false, 1.);
        for y in 0..81 {
            for x in 0..147 {
                let p = pos2(x as f32 + 0.5, y as f32 + 0.5);
                let inside = tris.iter().any(|&[a, b, c]| {
                    let cross = |u: egui::Vec2, v: egui::Vec2| u.x * v.y - u.y * v.x;
                    let det = cross(b - a, c - a);
                    let s = cross(p - a, c - a) / det;
                    let t = cross(b - a, p - a) / det;
                    s >= 0. && t >= 0. && s + t <= 1.
                });
                assert_eq!(has(&rects, x, y), inside, "sample {x},{y}");
            }
        }
    }
    #[test]
    fn transparent_texels_leave_holes_until_an_opaque_surface_is_behind_them() {
        use TextureWrapMode::{ClampToEdge, Repeat};
        let alpha = [255, 0, 0, 0, 255, 0, 0, 255];
        let cov = Coverage::new(
            [2, 1],
            &alpha,
            [Repeat, ClampToEdge],
            TextureFilter::Nearest,
        )
        .unwrap();
        assert!(!cov.visible(pos2(1.2, -3.), false));
        assert!(cov.visible(pos2(-0.2, 2.), false));
        let split = Coverage::new(
            [1, 2],
            &alpha,
            [Repeat, ClampToEdge],
            TextureFilter::Nearest,
        )
        .unwrap();
        assert!(split.visible(pos2(0., 1.1), false));
        assert!(!split.visible(pos2(0., 1.1), true));
        let smooth =
            Coverage::new([2, 1], &alpha, [ClampToEdge; 2], TextureFilter::Linear).unwrap();
        assert!(!smooth.visible(pos2(0.2, 0.), false));
        assert!(smooth.visible(pos2(0.3, 0.), false));
        let screen = Rect::from_min_max(Pos2::ZERO, pos2(60., 60.));
        let tri = [Pos2::ZERO, pos2(60., 0.), pos2(0., 60.)];
        let mut grid = Grid::new(screen);
        grid.triangle(
            tri,
            Some((&cov, [Pos2::ZERO, pos2(1., 0.), pos2(0., 1.)], false)),
        );
        let r = native_rects(screen, &grid.rectangles(), &[], false, 1.);
        assert!(!has(&r, 10, 10));
        assert!(has(&r, 40, 10));
        grid.triangle(tri, None);
        assert!(has(
            &native_rects(screen, &grid.rectangles(), &[], false, 1.),
            10,
            10
        ));
    }
    #[test]
    fn native_regions_follow_ui_drag_release_dpi_and_viewport_origin() {
        let screen = Rect::from_min_max(pos2(-80., -20.), pos2(20., 80.));
        let body = Arc::from([Rect::from_min_max(pos2(-60., 0.), pos2(-40., 20.))]);
        let popup = [Rect::from_min_max(pos2(-75., -15.), pos2(-70., -10.))];
        let mut c = RegionCache::default();
        for scale in [1., 1.5, 2.] {
            let z = |n: f32| (n * scale) as i32;
            let r = c.changed(screen, &body, &popup, false, scale).unwrap();
            assert!(has(r, z(7.), z(7.)) && has(r, z(27.), z(27.)) && !has(r, z(70.), z(70.)));
            assert!(c.changed(screen, &body, &popup, false, scale).is_none());
            assert!(has(
                c.changed(screen, &body, &[], true, scale).unwrap(),
                z(70.),
                z(70.)
            ));
            let r = c.changed(screen, &body, &[], false, scale).unwrap();
            assert!(!has(r, z(7.), z(7.)) && !has(r, z(70.), z(70.)) && has(r, z(27.), z(27.)));
        }
    }
    #[test]
    fn picking_reaches_visible_limb_through_front_mask() {
        use super::super::scene::Surface;
        let tri = [Pos2::ZERO, pos2(60., 0.), pos2(0., 60.)];
        let front = Surface {
            gloss: [0; 3],
            source: 1,
            texture: None,
            uv: [Pos2::ZERO, pos2(1., 0.), pos2(0., 1.)],
        };
        let back = Surface { source: 0, ..front };
        let mut model = Model::default();
        model.surfaces = vec![None, Some(Surface { source: 7, ..front })];
        let faces = [
            (
                0.,
                tri,
                egui::Color32::WHITE,
                Some(crate::Target::RightHand),
                Some(back),
            ),
            (
                1.,
                tri,
                egui::Color32::WHITE,
                Some(crate::Target::Head),
                Some(front),
            ),
        ];
        let cov = Coverage::new(
            [2, 1],
            &[0, 0, 0, 0, 255, 255, 255, 255],
            [TextureWrapMode::ClampToEdge; 2],
            TextureFilter::Nearest,
        )
        .unwrap();
        let sample =
            |p| visible_face(&faces, &model, |i| (i == 7).then_some(&cov), p).and_then(|f| f.3);
        assert_eq!(sample(pos2(10., 10.)), Some(crate::Target::RightHand));
        assert_eq!(sample(pos2(40., 10.)), Some(crate::Target::Head));
        assert_eq!(sample(pos2(55., 55.)), None);
    }
    #[test]
    fn mannequin_has_empty_corners_shadow_only_pixels_and_moving_hand() {
        let stats = |args: &[&str]| {
            let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let v: serde_json::Value =
                serde_json::from_str(&inspect_input_mask(&args).unwrap()).unwrap();
            let rects =
                |key: &str| serde_json::from_value::<Vec<[i32; 4]>>(v[key].clone()).unwrap();
            (rects("input"), rects("shadow"))
        };
        let (rest, shadow) = stats(&["mannequin"]);
        let (held, _) = stats(&["mannequin", "--hold", "left-hand,0.48,0.55,0.1"]);
        assert!(!has(&rest, 0, 0) && has(&rest, 220, 305));
        let mut diff = 0;
        let mut shadow_only = 0;
        for y in (0..610).step_by(4) {
            for x in (0..440).step_by(4) {
                diff += usize::from(has(&held, x, y) != has(&rest, x, y));
                shadow_only += usize::from(has(&shadow, x, y) && !has(&rest, x, y));
            }
        }
        assert!(diff > 10 && shadow_only > 100);
    }
}
