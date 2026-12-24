#version 330 core
// All lengths here are physical pixels. Only the chosen wallpaper is sampled.
uniform sampler2D paper;
uniform sampler2D haze;
uniform vec4 viewportPx; // x, y (OpenGL origin), width, height
uniform vec4 wallpaper;  // UV origin and UV per screen pixel
uniform vec4 material;   // radius, glass depth in radii, dimmer, diffusion
uniform vec4 light;      // local pointer, interaction range, rim gain
uniform vec4 fade;       // opacity, pixels per design point, clarity, recessed
uniform vec4 coat;       // body colour and its density
uniform vec4 tint;       // chosen widget colour and its density
out vec4 color;

const float IOR = 1.5;
const vec3 LUMA = vec3(0.2126,0.7152,0.0722);

vec3 displayColor(vec3 v) {
#ifdef DECODED_SRGB
    return mix(1.055*pow(v,vec3(1.0/2.4))-0.055,12.92*v,lessThan(v,vec3(0.0031308)));
#else
    return v;
#endif
}
vec3 sharpAt(vec2 uv) { return displayColor(textureLod(paper,uv,0.0).rgb)*material.z; }
vec3 softAt(vec2 uv) { return displayColor(textureLod(haze,uv,0.0).rgb)*material.z; }

// Colour behind glass gets richer, while bright areas are held back so white
// labels keep their contrast on any picture.
vec3 vibrant(vec3 c) {
    float y = dot(c,LUMA);
    return max(mix(vec3(y),c,1.45),0.0)/(1.0+0.55*y);
}
float grain(vec2 p) {
    return fract(52.9829189*fract(dot(p,vec2(0.06711056,0.00583715))))-0.5;
}
void main() {
    vec2 size = viewportPx.zw;
    vec2 p = gl_FragCoord.xy - viewportPx.xy;
    p.y = size.y - p.y;
    float px = max(1.0,fade.y);
    float halfMin = 0.5*min(size.x,size.y);
    float radius = min(material.x,halfMin);
    // Capsules keep round ends. Other shapes ease into the corner, so the
    // highlight has no visible seam where the straight side begins.
    float power = 2.0;
    if (radius < halfMin-1.5*px) {
        power = 2.5;
        radius = min(radius*1.2,halfMin);
    }
    vec2 delta = p - 0.5*size;
    vec2 q = abs(delta) - (0.5*size - radius);
    vec2 corner = max(q,0.0);
    float depth = radius - max(q.x,q.y);
    vec2 normal = vec2(0.0);
    if (corner.x+corner.y > 0.001) {
        float len = pow(pow(corner.x,power)+pow(corner.y,power),1.0/power);
        vec2 gradient = pow(corner/len,vec2(power-1.0));
        float slope = length(gradient);
        depth = (radius-len)/slope;
        normal = sign(delta)*gradient/slope;
    }
    if (depth < -0.5) discard;

    vec2 uv = wallpaper.xy + p*wallpaper.zw;
    vec2 across = delta/(0.5*size);
    vec2 toPointer = light.xy-p;
    float reach = length(toPointer);
    float near = 1.0-smoothstep(0.0,light.z,reach);
    vec2 lamp = normalize(vec2(-0.55,-0.835) + 0.6*near*toPointer/max(reach,1.0));
    // Position along the side matters as well as its normal. A highlight
    // therefore tapers along a straight edge instead of outlining it.
    float facing = dot(normal*0.62+across*0.42,lamp);
    float glint = pow(clamp(facing,0.0,1.0),2.0)+0.62*pow(clamp(-facing,0.0,1.0),2.4);
    float line = exp(-pow((depth-0.75*px)/(0.72*px),2.0));
    vec3 body;

    if (fade.w > 0.5) {
        // A recess: the rim shades it from the lamp side and the far lip
        // catches a little light.
        body = mix(vibrant(softAt(uv))*material.w,coat.rgb,coat.a);
        body *= 1.0-0.55*exp(-depth/(7.0*px))*clamp(0.35+dot(normal,lamp),0.0,1.0);
        body += light.w*line*(0.045+0.30*pow(clamp(-facing,0.0,1.0),1.5));
    } else {
        float t = clamp(depth/radius,0.0,1.0);
        float u = 1.0-t;
        // Snell refraction through a convex squircle bezel on a flat slab.
        // The slope and the bend both reach zero before the centre, which
        // leaves the area behind text undistorted.
        float u4 = u*u*u*u;
        float height = pow(max(1.0-u4,0.0),0.25);
        float incline = atan(u*u*u,max(height*height*height,1e-4));
        float bend = tan(incline-asin(sin(incline)/IOR));
        float shift = bend*radius*material.y*(0.55+0.45*height)*(1.0+0.12*near);
        vec2 inward = -normal*wallpaper.zw;
        vec2 bent = uv+inward*shift;
        float edge = 1.0-smoothstep(0.0,0.72,t);

        vec3 soft = softAt(bent)*material.w;
        float split = 0.055*edge;
        float reveal = max(edge*0.8,fade.z);
        body = soft;
        // The flat centre of frosted glass needs a single texture read.
        if (reveal > 0.0) {
            vec3 sharp = vec3(sharpAt(uv+inward*shift*(1.0-split)).r,
                              sharpAt(bent).g,
                              sharpAt(uv+inward*shift*(1.0+split)).b);
            body = mix(soft,sharp,reveal);
        }
        body = vibrant(body);
        // Light concentrated by the curved shoulder.
        body *= 1.0+0.20*edge*edge;

        float thin = 1.0-0.62*edge*(1.0-coat.a);
        vec3 shade = coat.rgb*(1.14-0.28*p.y/size.y);
        body = mix(body,shade,coat.a*thin);
        body = mix(body,tint.rgb,tint.a*(1.0-0.35*edge));

        // At grazing angles the rim mirrors its surroundings.
        float fresnel = u4*u;
        if (fresnel > 0.002) {
            vec3 outside = vibrant(sharpAt(uv-inward*radius*(0.35+0.9*u)));
            body += outside*fresnel*0.24*(1.0-coat.a*coat.a);
            vec3 hue = outside/max(max(outside.r,outside.g),max(outside.b,0.08));
            body += light.w*mix(vec3(1.0),hue,0.16)
                   *(line*(0.075+0.72*glint+0.20*near)
                    +exp(-depth/(3.2*px))*0.11*glint);
        }
        // A press or hover lights the slab from within.
        body += light.w*0.035*near*near;
    }
    body += grain(gl_FragCoord.xy)/255.0;
    float alpha = clamp(depth+0.5,0.0,1.0)*fade.x;
    color = vec4(clamp(body,0.0,1.0)*alpha,alpha);
}
