use super::{glow, Bloom, HasContext};
use std::sync::Mutex;

const VERTEX:&str=r#"
out vec2 uv;
void main(){
    uv=vec2(float((gl_VertexID<<1)&2),float(gl_VertexID&2));
    gl_Position=vec4(2.*uv-1.,0.,1.);
}"#;
const FRAGMENT:&str=r#"
in vec2 uv;
out vec4 pixel;
uniform sampler2D sceneTex, bright;
uniform int stage;
uniform vec2 strideUV;
uniform float threshold, intensity, saturationBoost;
uniform vec3 tint;
void main(){
    vec4 source=texture(sceneTex,uv);
    if(stage==0){
        // Only what the screen can show glows: brighter values are cut to white first.
        vec3 rgb=min(source.rgb/max(source.a,0.0001),vec3(1.));
        float peak=max(rgb.r,max(rgb.g,rgb.b));
        float delta=peak-threshold;
        float knee=threshold*0.5;
        float soft=clamp(delta+knee,0.,2.*knee);
        float excess=max(delta,soft*soft/(4.*knee+0.0001));
        float chroma=peak-min(rgb.r,min(rgb.g,rgb.b));
        float sat=chroma/max(peak,0.0001);
        float boosted=mix(sat,pow(sat,1./(1.+3.*saturationBoost)),smoothstep(0.,0.25,sat));
        vec3 hue=(peak-rgb)/max(chroma,0.0001);
        pixel=vec4(max(1.-boosted*hue,vec3(0.))*excess*source.a,0.);
    }else if(stage==1){
        vec3 blur=source.rgb*0.375;
        blur+=(texture(sceneTex,uv-strideUV).rgb+texture(sceneTex,uv+strideUV).rgb)*0.25;
        blur+=(texture(sceneTex,uv-2.*strideUV).rgb+texture(sceneTex,uv+2.*strideUV).rgb)*0.0625;
        pixel=vec4(blur,0.);
    }else{
        if(source.a<=0.){pixel=vec4(0.);return;}
        vec3 color=source.rgb/source.a+texture(bright,uv).rgb*tint*intensity;
        pixel=vec4(max(color,vec3(0.))*source.a,source.a);
    }
}"#;

struct Target{
    framebuffer:glow::Framebuffer, texture:glow::Texture, depth:Option<glow::Renderbuffer>,
    width:i32,height:i32,
    /// Several samples per pixel to draw into: smooth edges. Resolved into `texture`.
    smooth:Option<(glow::Framebuffer,glow::Renderbuffer)>,
}
impl Target{
    unsafe fn new(gl:&glow::Context,width:i32,height:i32,with_depth:bool)->Result<Self,String>{
        let framebuffer=gl.create_framebuffer()?;
        let texture=match gl.create_texture(){Ok(t)=>t,Err(e)=>{gl.delete_framebuffer(framebuffer);return Err(e)}};
        let mut target=Self{framebuffer,texture,depth:None,width,height,smooth:None};
        gl.bind_texture(glow::TEXTURE_2D,Some(texture));
        gl.tex_image_2d(glow::TEXTURE_2D,0,glow::RGBA16F as i32,width,height,0,glow::RGBA,glow::HALF_FLOAT,glow::PixelUnpackData::Slice(None));
        for (parameter,value) in [(glow::TEXTURE_MIN_FILTER,glow::LINEAR),(glow::TEXTURE_MAG_FILTER,glow::LINEAR),(glow::TEXTURE_WRAP_S,glow::CLAMP_TO_EDGE),(glow::TEXTURE_WRAP_T,glow::CLAMP_TO_EDGE)]{
            gl.tex_parameter_i32(glow::TEXTURE_2D,parameter,value as i32);
        }
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,Some(framebuffer));
        gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER,glow::COLOR_ATTACHMENT0,glow::TEXTURE_2D,Some(texture),0);
        if with_depth{
            let samples=gl.get_parameter_i32(glow::MAX_SAMPLES).min(4);
            if samples>=2 {
                if let (Ok(smooth),Ok(color),Ok(depth))=(gl.create_framebuffer(),gl.create_renderbuffer(),gl.create_renderbuffer()){
                    gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,Some(smooth));
                    gl.bind_renderbuffer(glow::RENDERBUFFER,Some(color));
                    gl.renderbuffer_storage_multisample(glow::RENDERBUFFER,samples,glow::RGBA16F,width,height);
                    gl.framebuffer_renderbuffer(glow::DRAW_FRAMEBUFFER,glow::COLOR_ATTACHMENT0,glow::RENDERBUFFER,Some(color));
                    gl.bind_renderbuffer(glow::RENDERBUFFER,Some(depth));
                    gl.renderbuffer_storage_multisample(glow::RENDERBUFFER,samples,glow::DEPTH_COMPONENT24,width,height);
                    gl.framebuffer_renderbuffer(glow::DRAW_FRAMEBUFFER,glow::DEPTH_ATTACHMENT,glow::RENDERBUFFER,Some(depth));
                    gl.bind_renderbuffer(glow::RENDERBUFFER,None);
                    if gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER)==glow::FRAMEBUFFER_COMPLETE && gl.get_error()==glow::NO_ERROR{
                        target.smooth=Some((smooth,color));target.depth=Some(depth);
                    }else{
                        gl.delete_framebuffer(smooth);gl.delete_renderbuffer(color);gl.delete_renderbuffer(depth);
                    }
                    gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,Some(framebuffer));
                }
            }
            if target.smooth.is_none(){
                let buffer=match gl.create_renderbuffer(){Ok(b)=>b,Err(e)=>{target.destroy(gl);return Err(e)}};
                target.depth=Some(buffer);
                gl.bind_renderbuffer(glow::RENDERBUFFER,Some(buffer));
                gl.renderbuffer_storage(glow::RENDERBUFFER,glow::DEPTH_COMPONENT24,width,height);
                gl.framebuffer_renderbuffer(glow::DRAW_FRAMEBUFFER,glow::DEPTH_ATTACHMENT,glow::RENDERBUFFER,Some(buffer));
                gl.bind_renderbuffer(glow::RENDERBUFFER,None);
            }
        }
        if gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER)!=glow::FRAMEBUFFER_COMPLETE{
            target.destroy(gl);return Err("RGBA16F framebuffer unavailable".into());
        }
        Ok(target)
    }
    unsafe fn bind(&self,gl:&glow::Context){
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,Some(self.smooth.map_or(self.framebuffer,|s|s.0)));
        gl.viewport(0,0,self.width,self.height);
    }
    /// Brings what was drawn with several samples per pixel into the texture.
    unsafe fn resolve(&self,gl:&glow::Context){
        let Some((smooth,_))=self.smooth else{return};
        let read=gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER,Some(smooth));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,Some(self.framebuffer));
        gl.blit_framebuffer(0,0,self.width,self.height,0,0,self.width,self.height,glow::COLOR_BUFFER_BIT,glow::NEAREST);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER,read);
    }
    unsafe fn destroy(&self,gl:&glow::Context){
        if let Some(depth)=self.depth{gl.delete_renderbuffer(depth);}
        if let Some((smooth,color))=self.smooth{gl.delete_framebuffer(smooth);gl.delete_renderbuffer(color);}
        gl.delete_framebuffer(self.framebuffer);gl.delete_texture(self.texture);
    }
}

pub(super) struct Frame{
    previous:Option<glow::Framebuffer>,viewport:[i32;4],scissor:bool,
}
pub(super) struct Post{
    program:glow::Program,vao:glow::VertexArray,
    targets:Mutex<Vec<Target>>,
    failed_size:Mutex<Option<[i32;2]>>,
}
impl Post{
    pub unsafe fn new(gl:&glow::Context,header:&str)->Result<Self,String>{
        let program=gl.create_program()?;
        for (kind,src) in [(glow::VERTEX_SHADER,VERTEX),(glow::FRAGMENT_SHADER,FRAGMENT)]{
            let shader=gl.create_shader(kind)?;
            gl.shader_source(shader,&format!("{header}{src}"));gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader){
                let error=gl.get_shader_info_log(shader);
                gl.delete_shader(shader);gl.delete_program(program);return Err(error);
            }
            gl.attach_shader(program,shader);gl.delete_shader(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program){
            let error=gl.get_program_info_log(program);gl.delete_program(program);return Err(error);
        }
        let vao=gl.create_vertex_array()?;
        Ok(Self{program,vao,targets:Mutex::default(),failed_size:Mutex::default()})
    }
    pub unsafe fn begin(&self,gl:&glow::Context)->Option<Frame>{
        let mut viewport=[0;4];gl.get_parameter_i32_slice(glow::VIEWPORT,&mut viewport);
        let (w,h)=(viewport[2],viewport[3]);
        if w<=0||h<=0{return None;}
        // Bound offscreen storage to six million full-resolution pixels and two quarter-size images.
        let scale=(6_000_000./(w as f64*h as f64)).sqrt().min(1.);
        let size=[((w as f64*scale) as i32).max(1),((h as f64*scale) as i32).max(1)];
        let previous=gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
        let mut targets=self.targets.lock().unwrap();
        if targets.first().is_none_or(|t|[t.width,t.height]!=size){
            if *self.failed_size.lock().unwrap()==Some(size){return None;}
            for t in targets.drain(..){t.destroy(gl);}
            for main in [true,false,false]{
                let [mut w,mut h]=size;
                if !main{w=(w/4).max(1);h=(h/4).max(1);}
                match Target::new(gl,w,h,main){
                    Ok(t)=>targets.push(t),
                    Err(e)=>{
                        for t in targets.drain(..){t.destroy(gl);}
                        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,previous);
                        *self.failed_size.lock().unwrap()=Some(size);
                        eprintln!("OpenANImates bloom unavailable: {e}");return None;
                    }
                }
            }
            *self.failed_size.lock().unwrap()=None;
            eprintln!("OpenANImates post target={}x{} smooth_edges={}",size[0],size[1],targets[0].smooth.is_some());
        }
        let scissor=gl.is_enabled(glow::SCISSOR_TEST);
        gl.disable(glow::SCISSOR_TEST);targets[0].bind(gl);
        gl.depth_mask(true);
        gl.clear_buffer_f32_slice(glow::COLOR,0,&[0.;4]);
        gl.clear(glow::DEPTH_BUFFER_BIT);
        Some(Frame{previous,viewport,scissor})
    }
    pub unsafe fn finish(&self,gl:&glow::Context,frame:Frame,bloom:Bloom){
        let targets=self.targets.lock().unwrap();
        let (scene,ping,pong)=(&targets[0],&targets[1],&targets[2]);
        gl.disable(glow::SCISSOR_TEST);
        scene.resolve(gl);gl.disable(glow::CULL_FACE);gl.disable(glow::DEPTH_TEST);gl.disable(glow::BLEND);
        gl.bind_vertex_array(Some(self.vao));gl.use_program(Some(self.program));
        let u=|key|gl.get_uniform_location(self.program,key);
        let bind=|unit,texture|{gl.active_texture(glow::TEXTURE0+unit);gl.bind_sampler(unit,None);gl.bind_texture(glow::TEXTURE_2D,Some(texture));};
        gl.uniform_1_i32(u("sceneTex").as_ref(),0);gl.uniform_1_i32(u("bright").as_ref(),1);
        let stage=u("stage");
        let iterations=bloom.iterations.min(8);
        let enabled=iterations>0 && bloom.intensity>0.;
        if enabled{
            ping.bind(gl);bind(0,scene.texture);bind(1,scene.texture);
            gl.uniform_1_i32(stage.as_ref(),0);gl.uniform_1_f32(u("threshold").as_ref(),bloom.threshold.max(0.));
            gl.uniform_1_f32(u("saturationBoost").as_ref(),bloom.saturation_boost.unwrap_or(0.).clamp(0.,1.));
            gl.draw_arrays(glow::TRIANGLES,0,3);
            gl.uniform_1_i32(stage.as_ref(),1);
            let stride=u("strideUV");
            for i in 0..iterations{
                let radius=1.+f32::from(i)*0.5;
                for (out,input,dx,dy) in [(pong,ping,radius/ping.width as f32,0.),(ping,pong,0.,radius/pong.height as f32)]{
                    out.bind(gl);bind(0,input.texture);
                    gl.uniform_2_f32(stride.as_ref(),dx,dy);gl.draw_arrays(glow::TRIANGLES,0,3);
                }
            }
        }
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,frame.previous);
        let [x,y,w,h]=frame.viewport;gl.viewport(x,y,w,h);
        if frame.scissor{gl.enable(glow::SCISSOR_TEST);}
        gl.enable(glow::BLEND);bind(0,scene.texture);bind(1,if enabled{ping.texture}else{scene.texture});
        gl.uniform_1_i32(stage.as_ref(),2);gl.uniform_1_f32(u("intensity").as_ref(),if enabled{bloom.intensity}else{0.});
        gl.uniform_3_f32(u("tint").as_ref(),bloom.tint[0],bloom.tint[1],bloom.tint[2]);
        gl.draw_arrays(glow::TRIANGLES,0,3);
    }
    pub unsafe fn destroy(&self,gl:&glow::Context){
        for t in self.targets.lock().unwrap().drain(..){t.destroy(gl);}
        gl.delete_vertex_array(self.vao);gl.delete_program(self.program);
    }
}
