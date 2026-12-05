layout(location=0) in vec3 position;
layout(location=1) in vec3 normal;
layout(location=2) in vec4 color;
layout(location=3) in vec2 baseUV;
layout(location=4) in vec4 maskAO;
layout(location=5) in vec4 specUVs;
layout(location=6) in vec2 normalUVs;
uniform vec2 outlineStep;
uniform vec3 clipScale,clipOffset;
uniform mat4 shadowMatrix;
uniform bool shadowPass;
uniform bool cameraPass;
uniform float casterBias; // how far a caster is set back from the light, in the depth of the shadow map
uniform bool catcher; // a quad over the whole view; the fragment stage finds the floor and the wall
out vec3 N;
out vec4 factor;
out vec2 uv;
out vec4 maskAndAO;
out vec4 specCoords;
out vec2 normalUV;
out vec3 cameraPosition;
out vec4 lightClip;
out vec3 cameraUVZ;
out vec2 frameNDC;
void main() {
    N=normal;
    factor=color;
    uv=baseUV;
    maskAndAO=maskAO;
    specCoords=specUVs;
    normalUV=normalUVs;
    cameraPosition=position*clipScale+clipOffset;
    lightClip=shadowMatrix*vec4(cameraPosition,1.);
    cameraUVZ=position*0.5+0.5;
    vec4 pos=shadowPass?(cameraPass?vec4(position,1.):lightClip+vec4(0.,0.,casterBias,0.)):(catcher?vec4(position.xy,0.,1.):vec4(position.xy+normal.xy*outlineStep, position.z, 1.0));
    frameNDC=pos.xy;
    gl_Position=pos;
}
