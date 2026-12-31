function rng(seed) {
  return () =>
    (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296;
}

export function createSkybox(layer) {
  const gl = layer.getContext("webgl2", {
    alpha: false,
    antialias: false,
    depth: false,
  });
  if (!gl) return null;
  const program = gl.createProgram();
  for (const [type, source] of [
    [
      gl.VERTEX_SHADER,
      `#version 300 es
      out vec2 screen;
      void main(){
        screen=vec2(gl_VertexID==1?3.:-1.,gl_VertexID==2?3.:-1.);
        gl_Position=vec4(screen,0.,1.);
      }`,
    ],
    [
      gl.FRAGMENT_SHADER,
      `#version 300 es
      precision highp float;
      in vec2 screen;
      uniform samplerCube stars;
      uniform vec2 halfFov;
      uniform vec4 basis;
      out vec4 color;
      void main(){
        vec2 ray=screen*halfFov;
        float y=ray.y*basis.z-basis.w;
        float z=-ray.y*basis.w-basis.z;
        vec3 direction=vec3(ray.x*basis.x+z*basis.y,y,z*basis.x-ray.x*basis.y);
        color=texture(stars,direction);
      }`,
    ],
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
  const texture = gl.createTexture(),
    cube = gl.TEXTURE_CUBE_MAP;
  gl.bindTexture(cube, texture);
  const face = document.createElement("canvas"),
    size = 1024;
  face.width = face.height = size;
  const c = face.getContext("2d"),
    random = rng(991);
  for (let i = 0; i < 6; i++) {
    c.globalAlpha = 1;
    c.fillStyle = "#030b10";
    c.fillRect(0, 0, size, size);
    for (let j = 0; j < 11000; j++) {
      const u = random() * 2 - 1,
        v = random() * 2 - 1;
      // Sample equal solid angles across the centre and corners of a face.
      if (random() > (1 + u * u + v * v) ** -1.5) continue;
      const x = ((u + 1) * size) / 2,
        y = ((v + 1) * size) / 2;
      const brightness = random() ** 5;
      c.globalAlpha = 0.09 + 0.38 * brightness;
      c.fillStyle = random() < 0.12 ? "#e3be94" : "#99bbd1";
      const r = 0.45 + 0.85 * brightness;
      c.fillRect(x - r / 2, y - r / 2, r, r);
    }
    gl.texImage2D(
      gl.TEXTURE_CUBE_MAP_POSITIVE_X + i,
      0,
      gl.RGBA,
      gl.RGBA,
      gl.UNSIGNED_BYTE,
      face,
    );
  }
  gl.generateMipmap(cube);
  gl.texParameteri(cube, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
  const basis = gl.getUniformLocation(program, "basis"),
    fov = gl.getUniformLocation(program, "halfFov");
  let last;
  return (w, h, yaw, angle, focal) => {
    const key = [w, h, yaw, angle, focal].join("/");
    if (key === last) return;
    last = key;
    if (layer.width !== w || layer.height !== h) {
      layer.width = w;
      layer.height = h;
      gl.viewport(0, 0, w, h);
    }
    gl.uniform4f(
      basis,
      Math.cos(yaw),
      Math.sin(yaw),
      Math.cos(angle),
      Math.sin(angle),
    );
    gl.uniform2f(fov, w / (2 * focal), h / (2 * focal));
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  };
}
