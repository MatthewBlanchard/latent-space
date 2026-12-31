// World units are schematic. The camera and the overlay share one projection.
// Y points up, Z towards the viewer. Zoom changes focal length, not eye position.
const vertex = `#version 300 es
in vec3 position;
uniform vec3 center;
uniform float radius, yaw, elevation, focal, distanceToEye;
uniform vec2 viewport, offset, planeOrigin;
out vec3 local, eye;
vec3 rotateView(vec3 p){
 float x=cos(yaw)*p.x-sin(yaw)*p.z, z=sin(yaw)*p.x+cos(yaw)*p.z;
 return vec3(x, cos(elevation)*p.y-sin(elevation)*z, sin(elevation)*p.y+cos(elevation)*z);
}
void main(){
 local=position;
 eye=rotateView(position);
 vec3 v=rotateView(center+position*radius-vec3(planeOrigin.x,0.,planeOrigin.y));
 float depth=distanceToEye-v.z;
 gl_Position=vec4(2.*(focal*v.xy+depth*offset)/viewport,depth*.99-.3,depth);
 gl_PointSize=clamp(focal*(.0004+fract(position.x*727.)*.0023)/depth,1.,5.);
}`;
const fragment = `#version 300 es
precision highp float;
in vec3 local, eye;
uniform vec3 center;
uniform vec4 tint;
uniform int kind;
out vec4 pixel;
float hash(vec3 p){
 p=fract(p*.1031);p+=dot(p,p.yzx+33.33);return fract((p.x+p.y)*p.z);
}
float noise(vec3 p){
 vec3 i=floor(p),u=fract(p);u=u*u*(3.-2.*u);
 vec2 o=vec2(0,1);
 return mix(mix(mix(hash(i),hash(i+o.yxx),u.x),mix(hash(i+o.xyx),hash(i+o.yyx),u.x),u.y),
 mix(mix(hash(i+o.xxy),hash(i+o.yxy),u.x),mix(hash(i+o.xyy),hash(i+o.yyy),u.x),u.y),u.z);
}
float terrain(vec3 p){
 float v=0., a=.5;
 for(int i=0;i<6;i++){v+=a*noise(p); p=p*2.06+2.1; a*=.51;}
 return v;
}
void main(){
 if(kind==-1){pixel=tint;return;}
 if(kind==-2){pixel=vec4(tint.rgb,.24+.7*hash(local));return;}
 if(kind==-3){
 float d=length(local);
 float band=.53+.16*sin(d*32.)+.09*sin(d*68.);
 pixel=vec4(tint.rgb,abs(d-1.86)<.034?.05:band);return;
 }
 vec3 n=normalize(local);
 float f=terrain(n*5.);
 float rim=pow(1.-max(0.,normalize(eye).z),3.);
 if(kind==0){
 float flame=terrain(n*9.+f*2.);
 pixel=vec4(mix(vec3(1.,.49,.14),vec3(1.,1.,.90),smoothstep(.15,.79,flame+.26*f-.27*rim)),1.);
 return;
 }
 float diffuse=dot(n,normalize(-center));
 vec3 albedo=tint.rgb*(.55+f*.8);
 if(kind==3){
 albedo=mix(vec3(.06,.32,.55),vec3(.41,.52,.32),smoothstep(.49,.51,f));
 albedo=mix(albedo,vec3(.94),smoothstep(.54,.67,terrain(n*9.+f*2.)));
 }
 if(kind==5 || kind==6){
 float lat=n.y+.07*(f-.5);
 float bands=.48+.21*sin(lat*26.)+.13*sin(lat*53.)+.12*sin(lat*103.)+.1*sin(lat*228.);
 albedo=mix(tint.rgb*vec3(.59,.46,.38),vec3(1.,.93,.8),bands);
 }
 vec3 light=albedo*(.085+1.14*sqrt(max(diffuse,0.)));
 light+=mix(tint.rgb,vec3(.7,.86,1.),.5)*rim*(.21+.68*max(diffuse,0.));
 pixel=vec4(light,1.);
}`;
const tau = 2 * Math.PI;
export const starRadius = 0.036;
const radii = [0.005, 0.008, 0.009, 0.006, 0.021, 0.017, 0.012, 0.011];
export const polar = (r, t, y = 0) => [r * Math.cos(t), y, r * Math.sin(t)];
const palette = [
  [0.73, 0.65, 0.56],
  [0.98, 0.76, 0.43],
  [0.33, 0.66, 0.94],
  [0.91, 0.41, 0.22],
  [0.96, 0.68, 0.46],
  [0.96, 0.85, 0.6],
  [0.49, 0.81, 0.88],
  [0.2, 0.42, 0.93],
];

export function orbitalRenderer(surface) {
  const gl = surface.getContext("webgl2", { antialias: true, alpha: true });
  if (!gl) return null;
  const program = gl.createProgram();
  for (const [type, source] of [
    [gl.VERTEX_SHADER, vertex],
    [gl.FRAGMENT_SHADER, fragment],
  ]) {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS))
      throw Error(gl.getShaderInfoLog(shader));
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS))
    throw Error(gl.getProgramInfoLog(program));
  gl.useProgram(program);
  const uniforms = {};
  for (const name of [
    "center",
    "radius",
    "yaw",
    "elevation",
    "focal",
    "distanceToEye",
    "viewport",
    "offset",
    "planeOrigin",
    "kind",
    "tint",
  ])
    uniforms[name] = gl.getUniformLocation(program, name);
  const attr = gl.getAttribLocation(program, "position");
  gl.enableVertexAttribArray(attr);
  gl.enable(gl.DEPTH_TEST);
  gl.enable(gl.BLEND);
  gl.blendFuncSeparate(
    gl.SRC_ALPHA,
    gl.ONE_MINUS_SRC_ALPHA,
    gl.ONE,
    gl.ONE_MINUS_SRC_ALPHA,
  );
  function geometry(points, mode) {
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(points), gl.STATIC_DRAW);
    return (center, radius, kind, color, alpha = 1) => {
      gl.bindBuffer(gl.ARRAY_BUFFER, buf);
      gl.vertexAttribPointer(attr, 3, gl.FLOAT, false, 0, 0);
      gl.uniform3fv(uniforms.center, center);
      gl.uniform1f(uniforms.radius, radius);
      gl.uniform1i(uniforms.kind, kind);
      gl.uniform4f(uniforms.tint, ...color, alpha);
      gl.drawArrays(mode, 0, points.length / 3);
    };
  }
  const globe = [],
    circle = [],
    rings = [],
    grid = [],
    debris = [];
  for (let j = 0; j < 48; j++) {
    const point = (i, k) =>
      polar(
        Math.sin((k * Math.PI) / 48),
        (tau * i) / 96,
        Math.cos((k * Math.PI) / 48),
      );
    for (let i = 0; i < 96; i++)
      globe.push(
        ...point(i, j),
        ...point(i + 1, j),
        ...point(i, j + 1),
        ...point(i, j + 1),
        ...point(i + 1, j),
        ...point(i + 1, j + 1),
      );
  }
  for (let i = 0; i <= 256; i++) {
    let t = (tau * i) / 256;
    circle.push(...polar(1, t));
    for (const r of [1.28, 2.26]) {
      let [x, , z] = polar(r, t);
      rings.push(x, 0.32 * x - 0.16 * z, z);
    }
  }
  for (let i = -28; i <= 28; i++) {
    let a = i * 0.185;
    grid.push(a, -0.045, -2.4, a, -0.045, 2.4, -2.4, -0.045, a, 2.4, -0.045, a);
  }
  let seed = 874;
  const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  for (let i = 0; i < 3100; i++)
    debris.push(
      ...polar(
        0.553 + (random() + random() - 1) * 0.042,
        random() * tau,
        (random() - 0.5) * 0.014,
      ),
    );
  const sphere = geometry(globe, gl.TRIANGLES),
    orbit = geometry(circle, gl.LINE_STRIP),
    ring = geometry(rings, gl.TRIANGLE_STRIP),
    plane = geometry(grid, gl.LINES),
    belt = geometry(debris, gl.POINTS);
  return function render(ctx, { w, h, view, system }) {
    const { X, Y, radius: R, yaw, angle: elevation, distance } = view;
    const d = ctx.canvas.width / w;
    if (
      surface.width !== ctx.canvas.width ||
      surface.height !== ctx.canvas.height
    ) {
      surface.width = ctx.canvas.width;
      surface.height = ctx.canvas.height;
    }
    const focal = R * distance,
      origin = [0, 0, 0];
    gl.viewport(0, 0, surface.width, surface.height);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.uniform2f(uniforms.viewport, w * d, h * d);
    gl.uniform2f(uniforms.planeOrigin, view.origin.x, view.origin.y);
    gl.uniform2f(uniforms.offset, (X - w / 2) * d, (h / 2 - Y) * d);
    gl.uniform1f(uniforms.focal, focal * d);
    gl.uniform1f(uniforms.distanceToEye, distance);
    gl.uniform1f(uniforms.yaw, yaw);
    gl.uniform1f(uniforms.elevation, elevation);
    function project([x, y, z], size = 0) {
      const p = view.project(x, z, y);
      return [p.x, p.y, size * R * p.depth];
    }
    const markers = [];
    function body(p, center, r, kind, color) {
      sphere(center, r, kind, color);
      markers.push([p, ...project(center, r)]);
    }
    body(system, origin, starRadius, 0, [1, 1, 1]);
    let saturn;
    const center = p => [p.position.x / 1000, 0, p.position.y / 1000];
    system.planets.forEach((p, i) => {
      const pos = center(p), a = Math.hypot(...pos);
      const r = radii[i] ?? 0.009;
      body(p, pos, r, i + 1, palette[i % 8]);
      if (i === 5) saturn = [pos, r];
      orbit(origin, a, -1, [0.72, 0.8, 0.84], 0.28);
      system.moons
        .filter((m) => m.parentId === p.id)
        .forEach((m) => {
          const moon = center(m);
          const b = Math.hypot(...moon.map((v,k) => v - pos[k]));
          body(
            m,
            moon,
            0.0025,
            10,
            [0.76, 0.77, 0.75],
          );
          orbit(pos, b, -1, [0.72, 0.8, 0.84], 0.19);
        });
    });
    gl.depthMask(false);
    plane(origin, 1, -1, [0.58, 0.72, 0.79], 0.095);
    if (system.asteroidBelts.length) belt(origin, 1, -2, [0.79, 0.72, 0.63]);
    if (saturn) ring(...saturn, -3, [0.97, 0.84, 0.64]);
    gl.depthMask(true);

    return { markers, project };
  };
}
