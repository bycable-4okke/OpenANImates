in vec3 N;
in vec4 factor;
in vec2 uv;
in vec4 maskAndAO;
in vec4 specCoords;
in vec2 normalUV;
in vec3 cameraPosition;
in vec4 lightClip;
in vec3 cameraUVZ;
in vec2 frameNDC;
out vec4 pixel;
uniform sampler2D baseMap, addMap, addMask, shadowMap, shadowMask, alphaMap, alphaMask, aoMap, specMap, specColorMap;
uniform vec4 alphaMode; // source factor, cutoff, glTF mode, procedural color flag
uniform vec4 lighting;  // threshold, softness, has toon, unlit
uniform vec3 shadowColor, specColor, outlineColor;
uniform vec4 surface;   // gloss power, AO strength, hair tinting, outline pass
uniform vec4 emissive;  // rgb: additive emissive tint; a: albedo-multiplied subtle eye/face glow
uniform float outlineMix; // 1.0: albedo*outlineColor (Ani & MixedLighting); <1.0: MToon FixedColor blend
uniform vec4 addStyle;  // intensity, albedo mix, bright cutoff, mask inversion
uniform vec2 maskRange;
uniform vec3 addTint, alphaTint;
uniform vec4 capStyle;  // shadow intensity/invert, alpha intensity/invert
uniform sampler2D normalMap, casterDepth, faceMap, faceMask;
uniform vec2 normalInfo;
uniform vec3 lightDir, lightColor, ambient, headLight, pointPosition, pointRadiance, scatterColor, rimColor;
uniform bool sceneLight, shadowPass, faceReplace;
uniform float pointRange, rimBaseMix, rimMasked; // rimMasked: the rim keeps to the mask of the additive layer
uniform vec4 skinShape, faceParams;
uniform vec4 styleParams; // albedo gain, shadow strength, rim mask, authored post style
uniform vec3 styleShadow;
uniform vec4 hairDye; // rgb: dye or material base colour; a: active dye blend weight for generic VRM hair
uniform vec3 shadowTuning; // filter radius in texels, strength, shadow value
uniform float specBaseMix; // share of the surface colour in its highlight
uniform bool nylon, nylonMask;
uniform bool catcher;
uniform vec4 catcherStyle; // opacity, metre, shadow-map UV per unit of length
uniform vec4 wallPlane, floorPlane; // view space: normal and its dot with a point of the plane
uniform float catcherSpan; // depth of the shadow map in units of length
uniform mat4 shadowMatrix;
uniform sampler2D detailMap, cameraDepth;
uniform vec3 shadowDirection, rimDepth, clipScale;
uniform vec2 shadowHSV;
uniform float metre, blush;
uniform vec2 nylonOrigin, nylonScale;
uniform vec3 frameCorner; // (rectWidth, rectHeight, cornerRadius) in logical points; z <= 0 disables clipping
float frameMask(){
    if(frameCorner.z<=0. || shadowPass)return 1.;
    vec2 halfSize=frameCorner.xy*0.5;
    vec2 p=frameNDC*halfSize;
    float r=min(frameCorner.z,min(halfSize.x,halfSize.y));
    vec2 q=abs(p)-(halfSize-vec2(r));
    float d=length(max(q,0.))+min(max(q.x,q.y),0.)-r;
    float aa=max(fwidth(d),0.75);
    return smoothstep(aa,-aa,d);
}
// Colours are lit as they are stored, without decoding to linear light and back: the look was
// authored that way, and every gain, tint and threshold of the package assumes it.
// A colour as it looks out of the light: the same hue, more saturated and `value` times as bright.
vec3 shaded(vec3 c,float value){
    float high=max(c.r,max(c.g,c.b)),low=min(c.r,min(c.g,c.b)),chroma=high-low;
    if(high<=0.)return c;
    float saturation=chroma/high;
    // Weak colours stay weak; the rest gain saturation.
    saturation=mix(saturation,pow(saturation,1./(1.+3.*shadowHSV.x*shadowHSV.y)),smoothstep(0.,0.25,saturation));
    vec3 hue=chroma>0.?(high-c)/chroma:vec3(0.); // 0 at the strongest channel, 1 at the weakest
    return high*mix(1.,value,shadowHSV.x)*(1.-saturation*hue);
}
float transition(float center,float width,float x){
    return width>0.00001?smoothstep(center-width*0.5,center+width*0.5,x):step(center,x);
}
// Orthographic camera depth expressed in metres, as in the character forward pass.
float rimSample(vec2 offset) {
    float gap=(texture(cameraDepth,cameraUVZ.xy+offset).r-cameraUVZ.z)*(-2.*clipScale.z)/metre;
    return clamp((gap-clamp(0.05+rimDepth.y,0.,1.))*10.,0.,1.);
}
float depthRim(vec3 light) {
    vec2 dir=light.xy/max(length(light.xy),0.0001);
    vec2 width=vec2(0.0054*0.875*0.707)*rimDepth.x*metre/clipScale.xy;
    vec2 offset=dir*width;
    vec2 spread=width*rimDepth.z;
    return min(min(rimSample(offset+vec2(spread.x,0.)),rimSample(offset-vec2(spread.x,0.))),
               min(rimSample(offset+vec2(0.,spread.y)),rimSample(offset-vec2(0.,spread.y))));
}
// The receiver steps off its surface and towards the light by one texel of the shadow map,
// farther the more it is turned from the light. Casters are drawn by their far side, so this
// small step is enough: a surface in the light is never in front of its own depth.
float visibility(vec3 n,float ndl){
    float gate=smoothstep(-0.04,0.14,clamp(ndl,-1.,1.));
    vec2 size=vec2(textureSize(casterDepth,0));
    vec2 texel=1.0/size;
    vec3 across=vec3(shadowMatrix[0][0],shadowMatrix[1][0],shadowMatrix[2][0]);
    vec3 along=vec3(shadowMatrix[0][2],shadowMatrix[1][2],shadowMatrix[2][2]);
    float turned=1.15-clamp(ndl,0.,1.);
    float texelLength=2./(max(length(across),1.e-6)*size.x); // one texel in the units of the scene
    vec3 uvz=(lightClip.xyz+mat3(shadowMatrix)*n*(texelLength*1.75*turned))*0.5+0.5;
    float bias=max(turned*length(along)/(max(length(across),1.e-6)*size.x)*1.8,0.0020);
    if(any(lessThan(uvz,vec3(0.))) || any(greaterThan(uvz,vec3(1.))))return gate;
    int taps = shadowTuning.x > 0. ? 4 : 2;
    float radius = shadowTuning.x > 0. ? shadowTuning.x : 0.5;
    float visible = 0.;
    for (int y = 0; y < taps; ++y) {
        for (int x = 0; x < taps; ++x) {
            vec2 offset = (vec2(x,y) / float(taps-1) * 2. - 1.) * texel * radius;
            vec2 sampleUV = uvz.xy + offset;
            if (any(lessThan(sampleUV, vec2(0.))) || any(greaterThan(sampleUV, vec2(1.)))) {
                visible += 1.0;
            } else {
                float depth = texture(casterDepth, sampleUV).r;
                visible += step(uvz.z - bias, depth);
            }
        }
    }
    return visible / float(taps*taps) * gate;
}
vec3 shadedNormal(vec3 n){
    if(normalInfo.x<0.5)return n;
    vec3 px=dFdx(cameraPosition),py=dFdy(cameraPosition);
    vec2 ux=dFdx(normalUV),uy=dFdy(normalUV);
    float det=ux.x*uy.y-ux.y*uy.x;
    if(abs(det)<1.e-12)return n;
    vec3 tangent=(px*uy.y-py*ux.y)/det, bitangent=(py*ux.x-px*uy.x)/det;
    tangent-=n*dot(n,tangent);
    if(dot(tangent,tangent)<1.e-12)return n;
    tangent=normalize(tangent);
    vec3 b=cross(n,tangent)*sign(dot(cross(n,tangent),bitangent));
    vec3 sampleN=texture(normalMap,normalUV).xyz*2.-1.;
    return normalize(tangent*sampleN.x*normalInfo.y+b*sampleN.y*normalInfo.y+n*sampleN.z);
}
// The shadow the character throws on the floor she stands on and on the wall behind her.
// Both surfaces are found per pixel: the view is orthographic, so a pixel sees along -z.
bool backdrop(out vec3 place){
    vec2 xy=cameraPosition.xy;
    if(floorPlane.z>1.e-4){
        vec3 onFloor=vec3(xy,(floorPlane.w-dot(floorPlane.xy,xy))/floorPlane.z);
        if(dot(wallPlane.xyz,onFloor)<=wallPlane.w){place=onFloor;return true;}
    }
    if(wallPlane.z<-1.e-4){
        vec3 onWall=vec3(xy,(wallPlane.w-dot(wallPlane.xy,xy))/wallPlane.z);
        if(dot(floorPlane.xyz,onWall)>=floorPlane.w){place=onWall;return true;}
    }
    return false;
}
float thrownShadow(vec3 place){
    vec3 uvz=(shadowMatrix*vec4(place,1.)).xyz*0.5+0.5;
    if(uvz.z<=0.)return 0.;
    // The wall stands behind everything the map holds: it is still shaded by what is in front.
    float depth=min(uvz.z,1.-1./65535.);
    float turn=6.2831853*fract(52.9829189*fract(dot(gl_FragCoord.xy,vec2(0.06711056,0.00583715))));
    vec2 unit=catcherStyle.zw*catcherStyle.y; // one metre in shadow-map UV
    // What is between the light and this place, and how far in front of it.
    float blockers=0.,nearest=0.;
    for(int tap=0;tap<8;++tap){
        float angle=turn+float(tap)*2.39996323;
        vec2 at=uvz.xy+sqrt((float(tap)+0.5)/8.)*vec2(cos(angle),sin(angle))*0.07*unit;
        if(any(lessThan(at,vec2(0.))) || any(greaterThan(at,vec2(1.))))continue;
        float seen=texture(casterDepth,at).r;
        if(seen<depth-0.002){blockers+=1.;nearest+=seen;}
    }
    if(blockers<0.5)return 0.;
    float gap=(depth-nearest/blockers)*catcherSpan/catcherStyle.y; // metres
    // Close to what throws it a shadow is crisp; it softens as the gap grows.
    float radius=clamp(0.012+0.11*gap,0.012,0.085);
    float dark=0.;
    for(int tap=0;tap<16;++tap){
        float angle=turn+float(tap)*2.39996323;
        vec2 at=uvz.xy+sqrt((float(tap)+0.5)/16.)*vec2(cos(angle),sin(angle))*radius*unit;
        if(any(lessThan(at,vec2(0.))) || any(greaterThan(at,vec2(1.))))continue;
        dark+=1.-step(depth-0.002,texture(casterDepth,at).r);
    }
    float fade = 1.0 / (1.0 + 0.85 * max(gap, 0.0));
    return dark/16.*catcherStyle.x*fade;
}
void main(){
    float cornerMask=frameMask();
    if(cornerMask<=0.)discard;
    if(catcher){
        vec3 place;
        if(!backdrop(place))discard;
        float shade=thrownShadow(place)*cornerMask;
        if(shade<=0.)discard;
        pixel=vec4(0.,0.,0.,shade);
        return;
    }
    if(shadowPass && alphaMode.z<0.5 && !nylonMask){
        pixel=vec4(1.);return;
    }
    vec4 texel=texture(baseMap,uv);
    float coverage=texel.a*alphaMode.x;
    if(nylonMask) {
        vec2 at=(maskAndAO.xy-nylonOrigin)*nylonScale;
        vec2 size=vec2(textureSize(detailMap,0));
        if(all(greaterThanEqual(at,vec2(0.))) && all(lessThan(at,size))) {
            vec2 pixelUV=at-0.5;
            vec2 footprint=clamp(fwidth(pixelUV),0.001,1.);
            vec2 subpixel=clamp((fract(pixelUV)-0.5)/footprint+0.5,0.,1.);
            vec2 damage=texture(detailMap,(floor(pixelUV)+0.5+subpixel)/size).rg;
            texel.rgb*=1.-0.45*damage.g;
            coverage=mix(coverage,1.,damage.g)*damage.r;
        }
    }
    if(alphaMode.w>0.5)coverage=factor.a;
    if(alphaMode.z<0.5 && !nylonMask)coverage=1.0;
    else if(alphaMode.z<0.5 && nylonMask){if(coverage<0.5)discard;coverage=1.0;}
    else if(alphaMode.z<1.5){if(coverage<alphaMode.y)discard;coverage=1.0;}
    if(coverage<=0.0)discard;
    if(shadowPass){
        if(alphaMode.z>1.5){
            ivec2 p=ivec2(gl_FragCoord.xy)%4;
            const float bayer[16]=float[16](0.,8.,2.,10.,12.,4.,14.,6.,3.,11.,1.,9.,15.,7.,13.,5.);
            if(coverage<(bayer[p.y*4+p.x]+0.5)/16.)discard;
        }
        pixel=vec4(1.);return;
    }
    vec3 albedo=texel.rgb*factor.rgb;
    if(surface.z>1.5){
        vec3 nativeHair=texel.rgb*factor.rgb;
        float luma=dot(texel.rgb,vec3(0.2126,0.7152,0.0722));
        float shade=clamp(0.28+0.92*pow(max(luma,0.001),0.55),0.18,1.15);
        albedo=mix(nativeHair,shade*hairDye.rgb,clamp(hairDye.a,0.,1.));
    }else if(surface.z>0.5){
        albedo=texel.rgb*hairDye.rgb;
    }
    if(alphaMode.w>0.5)albedo=factor.rgb;
    vec3 geometricNormal=normalize(gl_FrontFacing?N:-N);
    vec3 n=shadedNormal(geometricNormal);
    vec3 light=normalize(lightDir);
    if(nylon && !sceneLight) {
        vec3 lit=albedo*(max(ambient,vec3(0.35))+0.55*lightColor*abs(dot(n,light)));
        pixel=vec4(lit*coverage,coverage);
        return;
    }
    vec2 cap=vec2(0.5+0.5*n.x,0.5-0.5*n.y), maskUV=maskAndAO.xy;
    vec3 baseAlbedo=albedo;
    bool authored=sceneLight && styleParams.w>0.5;
    if(authored && addStyle.x>0.){
        float mask=texture(addMask,maskUV).g;
        mask=mix(mask,1.-mask,addStyle.w);
        float span=maskRange.y-maskRange.x;
        mask=abs(span)>0.00001?clamp((mask-maskRange.x)/span,0.,1.):step(maskRange.x,mask);
        vec3 capColor=pow(texture(addMap,cap).rgb,vec3(abs(1.+addStyle.z)));
        albedo+=capColor*addTint*mix(vec3(1.),baseAlbedo,addStyle.y)*addStyle.x*mask;
    }
    float signedLight=dot(n,light), d=max(signedLight,0.0);
    float ao=mix(1.0,texture(aoMap,maskAndAO.zw).r,surface.y);
    float band=transition(lighting.x,lighting.y,signedLight);
    if(faceParams.w>0.){
        // The face has its shadow drawn on a map. A texel is lit while its value is above a level
        // that falls as the light comes round to the front of the head.
        vec2 faceUV=maskAndAO.xy;
        if(headLight.x<0.)faceUV.x=2.*faceParams.y-faceUV.x;
        vec2 around=normalize(vec2(headLight.x,headLight.z)+vec2(0.,1.e-6));
        float level=0.5-0.5*around.y;
        float feather=max(faceParams.z,0.035);
        float drawn=smoothstep(level-feather,level+feather,texture(faceMap,faceUV).g+faceParams.x);
        float mask=clamp(texture(faceMask,maskAndAO.xy).g,0.,1.);
        // Where the map rules, the shape of the face itself casts no band.
        band=mix(1.,drawn,clamp(mask*faceParams.w,0.,1.))*mix(band,1.,faceReplace?mask:0.);
    }
    vec3 planeCross=cross(dFdx(cameraPosition),dFdy(cameraPosition));
    vec3 triNormal=dot(planeCross,planeCross)>1.e-12?normalize(planeCross):geometricNormal;
    if(dot(triNormal,geometricNormal)<0.)triNormal=-triNormal;
    float vis=sceneLight?mix(1.,visibility(triNormal,dot(triNormal,shadowDirection)),shadowTuning.y):1.;
    // The face takes no shadow from the hair and the body: only its own drawn one.
    if(faceParams.w>0.)vis=mix(vis,1.,clamp(texture(faceMask,maskAndAO.xy).g*faceParams.w,0.,1.));
    vec3 lit=albedo*(lighting.z>0.5?mix(shadowColor*ao,vec3(0.69*ao+0.31),band):vec3(0.69*ao+0.31*d));
    bool skin=skinShape.x>0.;
    float share=1.;
    if(sceneLight){
        if(lighting.z>0.5){
            // The share of the surface in the light; the scene's shadow strength hardens the band,
            // except on unmapped skin/faces where over-hardening creates sharp nose-to-mouth artifacts.
            float hardness=(skin && faceParams.w<=0.)?min(styleParams.y,1.05):styleParams.y;
            share=clamp(1.+hardness*(band*vis*ao-1.),0.,1.);
            // Skin in shadow is only tinted; everything else keeps its hue and gains saturation.
            vec3 shade=(skin?albedo:shaded(albedo,shadowTuning.z))*shadowColor;
            lit=mix(shade,albedo,share)*lightColor*mix(styleShadow,vec3(1.),share);
        }else lit=albedo*(ambient*ao+lightColor*d*vis);
    }
    float highlight=pow(max(dot(n,normalize(light+vec3(0.,0.,1.))),0.0),surface.x);
    vec3 spec=specColor*texture(specMap,specCoords.xy).a*texture(specColorMap,specCoords.zw).rgb;
    if(sceneLight&&surface.z>0.5){
        // Hair shines in a broad band where its gloss map allows, and only in the light.
        lit+=spec*mix(vec3(1.),baseAlbedo,specBaseMix)*max(dot(n,normalize(light+vec3(0.,0.,1.))),0.)*share;
    }else lit+=0.26*d*highlight*spec*mix(vec3(1.),baseAlbedo,specBaseMix)*(sceneLight?lightColor:vec3(1.))*vis;
    if(pointRange>0.){
        vec3 toLight=pointPosition-cameraPosition;
        float distanceToPoint=length(toLight);
        vec3 l=toLight/max(distanceToPoint,0.0001);
        float attenuation=pow(max(1.-pow(distanceToPoint/pointRange,2.),0.),2.);
        float diffuse=max(dot(n,l),0.);
        lit+=pointRadiance*attenuation*diffuse*(albedo+0.26*spec*pow(max(dot(n,normalize(l+vec3(0.,0.,1.))),0.),surface.x));
    }
    if(skinShape.y>0.){
        float rim=transition(skinShape.z,skinShape.w,1.-max(n.z,0.));
        if(sceneLight && rimDepth.x>0.)rim=depthRim(light);
        if(rimMasked>0.5)rim*=texture(addMask,maskUV).g;
        vec3 strength=sceneLight?skinShape.y*min(lightColor,vec3(2.)):vec3(styleParams.z*skinShape.y);
        lit+=rim*strength*rimColor*mix(vec3(1.),albedo,clamp(rimBaseMix,0.,1.));
    }
    if(capStyle.x>0.0){
        float mask=texture(shadowMask,maskUV).r;
        float w=clamp(capStyle.x*mix(mask,1.-mask,capStyle.y),0.,1.);
        lit*=mix(vec3(1.),texture(shadowMap,cap).rgb,w);
    }
    if(!authored && addStyle.x>0.0){
        float mask=texture(addMask,maskUV).r;
        mask=mix(mask,1.-mask,addStyle.w);
        mask=maskRange.y>maskRange.x?smoothstep(maskRange.x,maskRange.y,mask):step(maskRange.x,mask);
        vec3 c=texture(addMap,cap).rgb*addTint;
        float brightness=max(c.r,max(c.g,c.b));
        lit+=c*mix(vec3(1.),albedo,addStyle.y)*step(addStyle.z,brightness)*addStyle.x*mask;
    }
    if(capStyle.z>0.0){
        vec4 layer=texture(alphaMap,cap);
        float mask=texture(alphaMask,maskUV).r;
        float w=clamp(layer.a*capStyle.z*mix(mask,1.-mask,capStyle.w),0.,1.);
        lit=mix(lit,layer.rgb*alphaTint,w);
    }
    if(lighting.w<0.5)lit+=emissive.rgb+baseAlbedo*emissive.a;
    if(lighting.w>0.5)lit=albedo;
    if(surface.w>0.5)lit=mix(min(outlineColor,vec3(1.)),baseAlbedo*min(outlineColor,vec3(1.)),clamp(outlineMix,0.,1.)); // the outline is a line of the surface colour or darker, never a glow
    lit=max(lit*styleParams.x,vec3(0.));
    if(blush>0. && surface.w<0.5){
        // Unity samples these two textures bottom-up, imported glTF UVs are top-down.
        vec2 faceUV=vec2(uv.x,1.-uv.y);
        float side=step(0.507,faceUV.x);
        vec2 delta=faceUV-mix(vec2(0.3164,0.3781),vec2(0.6971,0.3848),side);
        vec2 maskUV=vec2(0.566,0.514)+delta*vec2(mix(-3.45,3.45,side),6.8);
        float amount=texture(detailMap,clamp(vec2(maskUV.x,1.-maskUV.y),0.,1.)).r
            *smoothstep(-0.06,0.,maskUV.x)*(1.-smoothstep(0.014,0.023,delta.y));
        lit*=mix(vec3(1.),vec3(1.,0.16382992,0.14622635),amount*blush*0.56078434);
    }
    if(skin && surface.w<0.5 && lighting.w<0.5){
        // Light spreads under the skin past the shadow edge, red the farthest.
        vec3 reach=vec3(0.55,0.28,0.14);
        float ndl=dot(geometricNormal,light);
        vec3 spread=max(clamp((ndl+reach)/(1.+reach),0.,1.)-max(ndl,0.),0.);
        float bright=clamp(dot(lit,vec3(0.2126,0.7152,0.0722)),0.,1.);
        lit+=baseAlbedo*(sceneLight?min(lightColor,vec3(2.)):vec3(1.))*scatterColor*spread*clamp(skinShape.x,0.,1.)*(1.-bright);
    }
    coverage*=cornerMask;
    pixel=vec4(lit*coverage,coverage);
}
