#version 300 es
precision highp float;
uniform sampler2D grain;
uniform vec2 size;
uniform float time;
out vec4 color;

float noise(vec2 p) {
  return texture(grain,p/256.).r;
}

// Unwrap each stream into radial and azimuthal coordinates. Differential
// rotation shears the clouds while the fine rings stay at fixed radii.
float gas(float r,float angle) {
  float a=angle+time/(.6+r)+3.*log(r);
  vec2 p=vec2(r*22.,a*2.);
  p.x+=.65*noise(p*.3);
  return pow(.48*noise(p)+.27*noise(p*3.1)+.16*noise(p*9.)+.09*noise(p*21.),2.)*4.;
}

void main(){
  vec2 uv=gl_FragCoord.xy/size;
  bool small=size.x<=760.;
  vec2 p=(uv-(small?vec2(.54,.71):vec2(.755,.51)))*size/
    (small?min(size.x*.215,size.y*.115):min(size.x*.125,size.y*.225));
  p=mat2(.966,-.259,.259,.966)*p;
  float r=length(p);
  float a=atan(p.y,p.x);
  float stars=noise(gl_FragCoord.xy);
  vec3 sky=vec3(.015,.026,.04)+vec3(.023,.032,.042)*noise(p*.8)*noise(p*3.);
  sky+=pow(stars,440.)*.49+pow(noise(gl_FragCoord.xy*.47),150.)*.28;
  sky*=smoothstep(1.,1.4,r);
  float outside=smoothstep(.99,1.,r);
  float light=.16*exp(-abs(r-1.)*1.65);
  // Lensed upper and lower images of the far side.
  float h=p.y>0.?1.:1.13;
  float arc=length(p*vec2(1.,h));
  float d=max(arc-1.,0.);
  light+=smoothstep(.0,.09,d)*exp(-d*4.)*gas(arc,abs(a))*abs(p.y)/r*(p.y>0.?1.2:.45);
  light+=.55*exp(-abs(r-1.)*42.)+1.7*exp(-abs(r-1.)*270.);
  light*=outside;
  // The extended disk and its rear arcs stop at the shadow.
  float y=p.y+.09;
  float radius=length(vec2(p.x,y*6.));
  float front=smoothstep(-.05,.08,-y);
  float disk=mix(radius,length(vec2(p.x,1.45+y*8.)),1.-front);
  disk=max(1.,disk);
  float band=exp(-abs(y)*5./(1.+.24*abs(p.x)));
  float stream=gas(disk,atan(abs(y)*6.,p.x));
  // Only the thin foreground stream passes in front of the hole.
  float nearDisk=1.-smoothstep(.04,.105,abs(y));
  light+=max(outside,nearDisk)*band*(.31+.86*stream)*smoothstep(1.15,1.85,disk)*exp(-.56*max(0.,disk-2.));
  light+=nearDisk*exp(-abs(y)*43.)*1.25*exp(-abs(p.x)*.42);
  light*=1.-.32*clamp(p.x,-1.,1.);
  vec3 glow=1.-exp(-vec3(1.9,.79,.32)*light);
  glow+=vec3(.05,.18,.35)*smoothstep(.7,2.8,light);
  float fade=small?smoothstep(.39,.63,uv.y):smoothstep(.29,.61,uv.x);
  color=vec4(sky*(.36+.64*fade)+glow*fade+(stars-.5)*.025*outside,1.);
}
