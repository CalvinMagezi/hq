// Turns a 3D model on the graphics chip. hq sends the triangles ready to upload (see /api/suite/mesh),
// and a frame is drawn only when the view changes, so a model left open costs nothing.

/** Bytes of one corner: position and normal as floats, then a colour. */
const STRIDE = 28
const AMBIENT = 0.45
const DEGREE = Math.PI / 180

const VERTEX = `
attribute vec3 position;
attribute vec3 normal;
attribute vec4 color;
uniform mat3 turn;
varying vec3 shade;
void main() {
  vec3 at = turn * position;
  vec3 facing = turn * normal;
  float lit = dot(facing.z < 0.0 ? -facing : facing, vec3(-0.37, 0.56, 0.74));
  shade = color.rgb * (${AMBIENT} + ${1 - AMBIENT} * max(lit, 0.0));
  gl_Position = vec4(at.xy * 0.95, -at.z * 0.5, 1.0);
}`

const FRAGMENT = `
precision mediump float;
varying vec3 shade;
void main() { gl_FragColor = vec4(shade, 1.0); }`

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
