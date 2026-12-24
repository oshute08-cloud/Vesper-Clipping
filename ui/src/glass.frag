#version 330 core
// All lengths here are physical pixels. Only the chosen wallpaper is sampled.
uniform sampler2D paper;
uniform sampler2D haze;
uniform vec4 viewportPx; // x, y (OpenGL origin), width, height
uniform vec4 wallpaper;  // UV origin and UV per screen pixel
uniform vec4 material;   // radius, bend, dimmer, frost
uniform vec4 light;      // local pointer, interaction range, rim gain
uniform vec4 fade;
out vec4 color;

vec3 displayColor(vec3 v) {
#ifdef DECODED_SRGB
    return mix(1.055*pow(v,vec3(1.0/2.4))-0.055,12.92*v,lessThan(v,vec3(0.0031308)));
#else
    return v;
#endif
}
void main() {
    vec2 size = viewportPx.zw;
    vec2 p = gl_FragCoord.xy - viewportPx.xy;
    p.y = size.y - p.y;
    float radius = min(material.x,0.5*min(size.x,size.y));
    vec2 delta = p - 0.5*size;
    vec2 q = abs(delta) - (0.5*size - radius);
    vec2 corner = max(q,0.0);
    float len = length(corner);
    float depth = radius - len - min(max(q.x,q.y),0.0);
    if (depth < -0.5) discard;
    vec2 uv = wallpaper.xy + p*wallpaper.zw;
    vec3 body = displayColor(textureLod(haze,uv,0.0).rgb) * material.z * material.w;
    float bevel = max(1.0,radius*0.91);
    if (depth < bevel) {
        vec2 normal = sign(delta)*corner/max(len,0.001);
        float t = clamp(depth/bevel,0.0,1.0);
        float slope = (1.0-t)*(1.0-t);
        vec2 toPointer = light.xy-p;
        float distancePx = length(toPointer);
        float proximity = 1.0-smoothstep(0.0,light.z,distancePx);
        vec2 lamp = normalize(vec2(-0.64,-0.85) + 0.75*proximity*toPointer/max(distancePx,1.0));
        // The lip reflects outward before the curved shoulder bends inward.
        float arc = smoothstep(0.0,0.16,t);
        float shift = (2.25*arc-0.28)*slope*material.y*(1.0+0.20*proximity);
        vec2 stepUV = normal*wallpaper.zw;
        vec2 bent = uv - stepUV*bevel*shift;
        float spread = min(1.3,0.045*radius)*slope*material.y;
        vec3 prism = vec3(textureLod(paper,bent-stepUV*spread,0.0).r,
                          textureLod(paper,bent,0.0).g,
                          textureLod(paper,bent+stepUV*spread,0.0).b);
        float fresnel = 1.0-smoothstep(0.10,0.92,t);
        body = mix(body,displayColor(prism)*(material.z+0.24),fresnel*0.91);
        float incidence = dot(normal,lamp);
        float spec = pow(max(incidence,0.0),3.0)+0.58*pow(max(-incidence,0.0),5.0);
        float lip = 1.0-smoothstep(0.35,1.85,depth);
        float caustic = 1.0-smoothstep(0.0,0.16,abs(t-0.34));
        body *= 1.0-0.30*fresnel*(1.0-lip);
        body += light.w*((0.13+0.84*spec+0.38*proximity)*lip
                        +caustic*(0.035+0.115*spec)+0.09*proximity*slope);
    }
    float alpha = clamp(depth+0.5,0.0,1.0)*fade.x;
    color = vec4(clamp(body,0.0,1.0)*alpha,alpha);
}
