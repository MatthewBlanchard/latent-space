const dialog = document.querySelector("dialog");
const repo = "https://github.com/MatthewBlanchard/latent-space";
function show(title, description, label, url) {
  document.querySelector("#heading").textContent = title;
  document.querySelector("#info").textContent = description;
  const action = document.querySelector("#action");
  action.textContent = label;
  action.href = url;
  dialog.showModal();
}
document.querySelector("#signup").onclick = () =>
  show(
    "Sign up for updates",
    "The official server is still in development. To get release notifications, sign in to GitHub and choose Watch → Custom → Releases → Apply.",
    "Open GitHub ↗",
    repo,
  );
document.querySelector("#discord").onclick = () =>
  show(
    "Astra Orba Discord",
    "The public invite is coming soon. In the meantime, share ideas and report bugs on GitHub.",
    "Visit GitHub issues ↗",
    repo + "/issues",
  );

async function animate() {
  const canvas = document.querySelector("canvas");
  const gl = canvas.getContext("webgl2", { alpha: true, antialias: false });
  if (!gl) return;
  const program = gl.createProgram();
  function attach(type, source) {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS))
      throw Error(gl.getShaderInfoLog(shader));
    gl.attachShader(program, shader);
  }
  attach(
    gl.VERTEX_SHADER,
    `#version 300 es
void main(){
gl_Position=vec4(gl_VertexID==1?3.:-1.,gl_VertexID==2?3.:-1.,0.,1.);
}`,
  );
  attach(gl.FRAGMENT_SHADER, await (await fetch("hole.frag")).text());
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS))
    throw Error(gl.getProgramInfoLog(program));
  gl.useProgram(program);
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
  const noise = new Uint8Array(256 * 256);
  crypto.getRandomValues(noise);
  gl.texImage2D(
    gl.TEXTURE_2D,
    0,
    gl.R8,
    256,
    256,
    0,
    gl.RED,
    gl.UNSIGNED_BYTE,
    noise,
  );
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  const size = gl.getUniformLocation(program, "size");
  const time = gl.getUniformLocation(program, "time");
  const motion = document.querySelector("#motion");
  const preference = matchMedia("(prefers-reduced-motion: reduce)");
  let paused = preference.matches,
    elapsed = 0,
    last = 0,
    frame;
  function draw() {
    gl.uniform1f(time, elapsed);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
  function resize() {
    canvas.width = innerWidth;
    canvas.height = innerHeight;
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.uniform2f(size, canvas.width, canvas.height);
    draw();
  }
  function tick(now) {
    if (now - last >= 32) {
      elapsed += Math.min(now - last, 60) * 0.00065;
      last = now;
      draw();
    }
    frame = requestAnimationFrame(tick);
  }
  function update() {
    cancelAnimationFrame(frame);
    motion.textContent = paused ? "Play animation" : "Pause animation";
    if (!paused && !document.hidden) frame = requestAnimationFrame(tick);
  }
  motion.onclick = () => {
    paused = !paused;
    update();
  };
  preference.onchange = () => {
    paused = preference.matches;
    update();
  };
  document.addEventListener("visibilitychange", update);
  window.addEventListener("resize", resize);
  motion.hidden = false;
  resize();
  update();
}
animate().catch(console.error);
