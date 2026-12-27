// Turns a 3D model on the graphics chip. hq sends the triangles ready to upload (see /api/suite/mesh),
// and a frame is drawn only when the view changes, so a model left open costs nothing.

/** Bytes of one corner: position and normal as floats, then a colour. */
const STRIDE = 28
// The same light as the drawn pictures (solid/raster.rs).
const AMBIENT = 0.45
const KEY = 0.48
const SKY = 0.15
const SHEEN = 0.10
const DEGREE = Math.PI / 180

const VERTEX = `
attribute vec3 position;
attribute vec3 normal;
attribute vec4 color;
uniform mat3 turn;
varying vec3 front;
varying vec3 back;
vec3 lit(vec3 n) {
  float key = max(dot(n, vec3(-0.37, 0.56, 0.74)), 0.0);
  vec3 base = color.rgb * (${AMBIENT} + ${KEY} * key + ${SKY} * (0.5 + 0.5 * n.y));
  float shine = max(dot(n, vec3(-0.198, 0.299, 0.933)), 0.0);
  if (color.a > 0.9) return base + ${SHEEN} * key * key;
  if (color.a > 0.5) return base + 0.5 * pow(shine, 30.0);
  float mirrored = 0.2 * max(n.y, 0.0) + 0.6 * pow(shine, 6.0);
  return color.rgb * (0.7 * (${AMBIENT} + ${KEY} * key + ${SKY} * (0.5 + 0.5 * n.y)) + mirrored) + 0.35 * pow(shine, 30.0);
}
void main() {
  vec3 at = turn * position;
  vec3 facing = turn * normal;
  front = lit(facing);
  back = lit(-facing);
  gl_Position = vec4(at.xy * 0.95, -at.z * 0.5, 1.0);
}`

const FRAGMENT = `
precision mediump float;
varying vec3 front;
varying vec3 back;
void main() { gl_FragColor = vec4(gl_FrontFacing ? front : back, 1.0); }`

/** Column-major turn of `yaw` degrees around the upright axis, then `pitch` towards the viewer. */
export function turnMatrix(yaw: number, pitch: number): number[] {
  const [sy, cy, sp, cp] = [Math.sin(yaw * DEGREE), Math.cos(yaw * DEGREE), Math.sin(pitch * DEGREE), Math.cos(pitch * DEGREE)]
  return [cy, sy * sp, -sy * cp, 0, cp, sp, sy, -cy * sp, cy * cp]
}

/** A turnable view of `mesh` on `canvas`, or null where the browser has no WebGL. */
export function modelView(canvas: HTMLCanvasElement, mesh: ArrayBuffer) {
  const gl = canvas.getContext('webgl', { antialias: true })
  if (!gl) return null
  const program = gl.createProgram()!
  for (const [type, source] of [
    [gl.VERTEX_SHADER, VERTEX],
    [gl.FRAGMENT_SHADER, FRAGMENT],
  ] as const) {
    const shader = gl.createShader(type)!
    gl.shaderSource(shader, source)
    gl.compileShader(shader)
    gl.attachShader(program, shader)
  }
  gl.linkProgram(program)
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return null
  gl.useProgram(program)
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
  gl.bufferData(gl.ARRAY_BUFFER, mesh, gl.STATIC_DRAW)
  const attribute = (name: string, size: number, type: number, offset: number) => {
    const at = gl.getAttribLocation(program, name)
    gl.enableVertexAttribArray(at)
    gl.vertexAttribPointer(at, size, type, type === gl.UNSIGNED_BYTE, STRIDE, offset)
  }
  attribute('position', 3, gl.FLOAT, 0)
  attribute('normal', 3, gl.FLOAT, 12)
  attribute('color', 4, gl.UNSIGNED_BYTE, 24)
  gl.enable(gl.DEPTH_TEST)
  const turn = gl.getUniformLocation(program, 'turn')
  return {
    draw(yaw: number, pitch: number) {
      gl.viewport(0, 0, canvas.width, canvas.height)
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT)
      gl.uniformMatrix3fv(turn, false, turnMatrix(yaw, pitch))
      gl.drawArrays(gl.TRIANGLES, 0, mesh.byteLength / STRIDE)
    },
    close: () => gl.getExtension('WEBGL_lose_context')?.loseContext(),
  }
}
