import type { AudioLevel, OrbPhase } from "./types";

const VERTEX_SHADER = `#version 300 es
precision highp float;
const vec2 POS[3] = vec2[3](
  vec2(-1.0, -1.0),
  vec2( 3.0, -1.0),
  vec2(-1.0,  3.0)
);
out vec2 vUv;
void main() {
  vec2 p = POS[gl_VertexID];
  vUv = p;
  gl_Position = vec4(p, 0.0, 1.0);
}
`;

// Titan Reference Banner Orb Shader (1:1 silk-aurora liquid glass sphere)
// - Smoked obsidian / space-charcoal glass body (#060F15 -> #0C1B24 -> #181C1E)
// - Double-edge steel-slate / blue-gray Fresnel rim ring
// - Wide curved upper dome specular glass reflection + delicate upper-left rim sheen
// - Subtle drifting turquoise-blue Titan planetary cloud haze in lower-left inner hemisphere
// - Signature multi-layered silk aurora wave spanning cleanly rim-to-rim (x = -1..+1):
//     Layer 1: Razor-crisp white-cyan core filament (#FFFFFF + #5FFBF1) crossing (0,0) with focal flare
//     Layers 2-4: Translucent silk/organza veil ribbons (#12D6B8, #2DE2E6, #0A8F86) with glowing edges
//     + ultra-fine soft stardust grain inside the wave folds (additive glow)
// - Calm breathing pinpoint aura dot on rim when Wake Word Standby is armed
// - Strictly GLSL ES 3.00 safe: zero inverted smoothstep, zero pow() on signed deltas!
const FRAGMENT_SHADER = `#version 300 es
precision highp float;

in vec2 vUv;
out vec4 fragColor;

uniform float uTime;         // slow ambient clock (idle breathing, haze drift, wake dot)
uniform float uPhase;        // decoupled slow hypnotic ribbon drift phase
uniform float uActive;       // 0.0 idle -> 1.0 listening
uniform float uHover;        // 0.0 -> 1.0 hover sheen
uniform float uWakeStandby;  // 0.0 -> 1.0 calm breathing pinpoint dot when "Titan" wake word is ON
uniform float uEnv;          // asymmetric LPF + critically-damped spring voice envelope (0..1)
uniform float uFinalizing;   // 0.0 -> 1.0 gentle inward glow
uniform float uError;        // 0.0 -> 1.0 amber tint
uniform float uCmdPulse;     // 0.0 -> 1.0 rim pulse on command / lang switch
uniform float uLangMix;      // 0.0 = FA (#12D6B8), 1.0 = EN (#38BDF8 + #12D6B8)
uniform float uDownloading;  // 0.0 -> 1.0 download ring
uniform float uLoading;      // 0.0 -> 1.0 loading spinner
uniform float uProgress;     // 0.0 -> 1.0 download fraction
uniform float uRadius;       // exact logical sphere radius in NDC

float hash21(vec2 p) {
  p = fract(p * vec2(127.1, 311.7));
  p += dot(p, p + 34.23);
  return fract(p.x * p.y);
}

float vnoise(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(hash21(i), hash21(i + vec2(1.0, 0.0)), f.x),
    mix(hash21(i + vec2(0.0, 1.0)), hash21(i + vec2(1.0, 1.0)), f.x),
    f.y
  );
}

// Low-frequency smooth planetary cloud haze (Saturn's moon Titan depth)
float fbmCloud(vec2 p) {
  float v = 0.0;
  float a = 0.5;
  mat2 rot = mat2(0.80, -0.60, 0.60, 0.80);
  for (int i = 0; i < 4; i++) {
    v += a * vnoise(p);
    p = rot * p * 2.03 + vec2(1.3, 7.9);
    a *= 0.5;
  }
  return v;
}

// Translucent silk / organza veil ribbon: glowing outer rim edge fading inward into translucent body
vec2 silkVeil(float y, float yEdge, float yRef, float edgeW) {
  float dEdge = abs(y - yEdge);
  float edgeGlow = exp(-(dEdge * dEdge) / max(edgeW * edgeW, 1e-5));
  float lo = min(yEdge, yRef);
  float hi = max(yEdge, yRef);
  float inside = smoothstep(lo - edgeW * 0.8, lo + edgeW * 0.4, y)
               * (1.0 - smoothstep(hi - edgeW * 0.4, hi + edgeW * 0.8, y));
  // Bias opacity stronger toward the curved edge of the silk fold
  float span = max(hi - lo, 0.025);
  float rel = clamp(1.0 - dEdge / span, 0.0, 1.0);
  float bodyFill = inside * (0.14 + 0.42 * rel * rel);
  return vec2(edgeGlow, bodyFill);
}

void main() {
  vec2 p = vUv;
  float r = length(p);

  float breath = sin(uTime * 0.92) * 0.006 * (1.0 - uActive);
  float voiceSwell = uEnv * 0.032 * uActive;
  float rad = min(0.75, uRadius + breath + voiceSwell);

  // Reference Titan palette
  vec3 cDeepCore   = vec3(0.024, 0.059, 0.082); // #060F15
  vec3 cSmokedBody = vec3(0.047, 0.106, 0.141); // #0C1B24
  vec3 cBevelDark  = vec3(0.094, 0.110, 0.118); // #181C1E
  vec3 cSteelRim   = vec3(0.560, 0.655, 0.725); // steel-slate/blue-gray glass rim

  vec3 cTurquoise  = vec3(0.071, 0.839, 0.722); // #12D6B8
  vec3 cCyan       = vec3(0.176, 0.886, 0.902); // #2DE2E6
  vec3 cDeepTeal   = vec3(0.039, 0.561, 0.525); // #0A8F86
  vec3 cBloomCyan  = vec3(0.373, 0.984, 0.945); // #5FFBF1
  vec3 cIceBlueEn  = vec3(0.220, 0.741, 0.973); // #38BDF8
  vec3 cWhite      = vec3(1.000, 1.000, 1.000);
  vec3 cAmberErr   = vec3(1.000, 0.420, 0.208);

  // Subtle EN secondary accent shift while keeping identical silhouette & clarity
  vec3 secRibbon = mix(cCyan, cIceBlueEn, uLangMix * 0.72);
  vec3 priRibbon = mix(cTurquoise, mix(cIceBlueEn, cTurquoise, 0.42), uLangMix * 0.55);
  vec3 deepRibbon = mix(cDeepTeal, vec3(0.055, 0.365, 0.585), uLangMix * 0.62);

  // Soft outer atmospheric halo (fades to 0 strictly before canvas edge r = 0.99)
  float outerDist = max(0.0, r - rad);
  float outerFade = 1.0 - smoothstep(rad + 0.008, 0.99, r);
  float haloTight = exp(-outerDist * 18.0) * outerFade;
  float haloWide  = exp(-outerDist * 6.4) * outerFade;
  float haloGain  = mix(0.20 + uHover * 0.08 + uWakeStandby * 0.05, 0.38 + uEnv * 0.36, uActive)
                  + uCmdPulse * 0.28;
  vec3 haloTint = mix(deepRibbon, priRibbon, 0.60);
  haloTint = mix(haloTint, cAmberErr, uError * 0.72);
  vec3 outCol = haloTint * (haloTight * 0.50 + haloWide * 0.50) * haloGain;
  float outAlpha = clamp((haloTight * 0.44 + haloWide * 0.44) * haloGain, 0.0, 1.0);

  // HiDPI anti-aliased sphere mask
  float aa = max(fwidth(r), 0.006);
  float sphereMask = 1.0 - smoothstep(rad - aa, rad + aa, r);

  if (sphereMask > 0.001) {
    vec2 n = p / rad;
    float nr2 = dot(n, n);
    float nr = sqrt(max(nr2, 0.0));
    float nz = sqrt(max(0.0, 1.0 - min(nr2, 1.0)));
    float oneMinusNz = max(1e-4, 1.0 - nz);
    float fresnel = pow(oneMinusNz, 2.5);
    float softRim = pow(oneMinusNz, 1.55);

    // 1. Sculpted translucent dark obsidian glass body
    float shade = clamp(0.45 + n.y * 0.36 - n.x * 0.14, 0.0, 1.0);
    vec3 glass = mix(cDeepCore, cSmokedBody, shade);
    // Subtle dark vignette framing the inner walls
    glass = mix(glass, cDeepCore * 0.48, smoothstep(0.32, 0.99, nr) * 0.72);

    // 2. Soft slow-drifting misty turquoise-blue planetary cloud haze (lower-left Titan moon depth)
    vec2 cloudUv = n * 2.1 + vec2(uTime * 0.025, -uTime * 0.012);
    float cloudTex = fbmCloud(cloudUv);
    float cloudZone = exp(-dot(n - vec2(-0.32, -0.46), n - vec2(-0.32, -0.46)) * 2.35);
    float cloudMask = cloudZone * (1.0 - smoothstep(0.68, 0.97, nr)) * smoothstep(0.30, 0.80, cloudTex);
    glass += mix(deepRibbon, priRibbon, 0.32) * cloudMask * (0.46 + 0.18 * uActive + 0.16 * uEnv * uActive);

    // Subtle upper-right teal atmospheric bounce matching banner sphere
    float trBounce = exp(-dot(n - vec2(0.48, 0.36), n - vec2(0.48, 0.36)) * 3.8);
    glass += deepRibbon * trBounce * (0.28 + 0.22 * uActive);

    // 3. Signature Multi-Layered Silk Aurora Wave spanning rim-to-rim (x = -1.0 .. +1.0)
    //    Slow hypnotic horizontal phase uPhase (decoupled from voice frequency!).
    float ph = uPhase;
    // Crest expansion strictly driven by smoothed envelope uEnv
    float crestScale = mix(0.96, 1.15 + uEnv * 0.92, uActive);
    float coreAmp = 0.078 * mix(0.92, 1.08 + uEnv * 0.28, uActive);

    // Exact rim-to-rim taper: converges to crisp luminous entry/exit points at x = -1 and x = +1
    float xClamped = clamp(abs(n.x), 0.0, 1.0);
    float rimTaper = 1.0 - smoothstep(0.05, 1.0, xClamped * xClamped);
    // Keep soft inner visibility right up to the curved glass wall
    float innerClip = 1.0 - smoothstep(0.94, 0.995, nr);

    // Layer 1: Graceful smooth S-curve crossing exact center (0, 0)
    float yCore = -sin(n.x * 3.14159265 + sin(ph * 0.45) * 0.16) * coreAmp * (0.35 + 0.65 * rimTaper);

    // Layers 2-4: Three overlapping translucent silk veil ribbons weaving above & below core
    float yV2 = sin(n.x * 4.55 - ph * 0.85 + 0.35) * 0.215 * crestScale * rimTaper;
    float yV3 = -sin(n.x * 3.65 + ph * 0.72 + 0.95) * 0.185 * crestScale * rimTaper;
    float yV4 = sin(n.x * 5.20 + ph * 0.64 - 1.10) * 0.135 * crestScale * rimTaper;

    vec2 v2 = silkVeil(n.y, yV2, yCore, 0.015);
    vec2 v3 = silkVeil(n.y, yV3, yCore, 0.017);
    vec2 v4 = silkVeil(n.y, yV4, yV3 * 0.35, 0.013);

    // Subtle soft stardust grain suspended ONLY inside the silk wave folds (dreamy static+slow drift)
    float foldDensity = clamp(v2.y + v3.y + v4.y, 0.0, 1.0);
    float dust = hash21(floor(vec2(n.x * 135.0 + ph * 1.1, n.y * 135.0)));
    float sparkle = smoothstep(0.76, 0.99, dust) * foldDensity * (0.28 + 0.32 * uEnv * uActive);

    // Razor-crisp core filament + tight bloom (#FFFFFF core + #5FFBF1 tight halo)
    float dCore = abs(n.y - yCore);
    float coreLine  = exp(-(dCore * dCore) / 0.00028); // razor crisp
    float coreTight = exp(-(dCore * dCore) / 0.0022);  // #5FFBF1 tight bloom
    float coreWide  = exp(-(dCore * dCore) / 0.015);   // soft ambient cyan bloom

    // Intense glowing focal flare at exact center crossover (0, 0)
    float centerFlare = exp(-(n.x * n.x * 5.8 + n.y * n.y * 34.0));
    float flareBoost = 0.56 + 0.34 * uActive + 0.48 * uEnv * uActive + uFinalizing * 0.35;

    // Gentle side entry/exit rim kiss flares at x = ±0.98
    float sideKiss = (exp(-dot(n - vec2(-0.96, 0.0), n - vec2(-0.96, 0.0)) * 28.0)
                    + exp(-dot(n - vec2( 0.96, 0.0), n - vec2( 0.96, 0.0)) * 28.0)) * 0.24;

    float waveIntensity = mix(0.92 + uHover * 0.12, 1.08 + uEnv * 0.50, uActive) + uCmdPulse * 0.25;

    // Additive silk aurora accumulation
    vec3 aurora = vec3(0.0);
    aurora += deepRibbon * (v2.y * 0.85 + v3.y * 0.95 + v4.y * 0.72 + coreWide * 0.46);
    aurora += priRibbon  * (v2.x * 0.76 + v3.x * 0.86 + v4.y * 0.45 + coreWide * 0.34);
    aurora += secRibbon  * (v4.x * 0.82 + v2.x * 0.34 + sideKiss);
    aurora += cBloomCyan * (coreTight * 0.88 + sparkle * 0.85 + (v2.x + v3.x) * 0.20);
    aurora += cWhite     * (coreLine * 1.18 + centerFlare * flareBoost);

    aurora = mix(aurora, vec3(dot(aurora, vec3(0.25, 0.62, 0.13))) * cAmberErr * 1.4, uError * 0.75);
    glass += aurora * innerClip * waveIntensity;

    // Subtle internal glass edge teal reflection
    glass += priRibbon * fresnel * (0.28 + 0.22 * uActive + 0.30 * uEnv * uActive + uCmdPulse * 0.45);

    // 4. Wide smooth curved specular glass dome reflection crescent across upper hemisphere
    vec2 domeP = n - vec2(0.06, -0.06);
    float domeArcD = abs(length(domeP) - 0.84);
    float domeArc = exp(-(domeArcD * domeArcD) / 0.0022);
    float domeMask = smoothstep(-0.08, 0.52, n.y) * (1.0 - smoothstep(-0.56, 0.48, n.x));
    glass += cWhite * domeArc * domeMask * (0.48 + uHover * 0.10);

    // Broad soft upper dome cap wash
    vec2 capP = vec2(n.x * 0.96, (n.y - 0.56) * 1.62);
    float capGlow = exp(-dot(capP, capP) * 3.4);
    glass += vec3(0.88, 0.95, 1.00) * capGlow * 0.22;

    // Delicate upper-left rim sheen + secondary crisp upper-right specular highlight
    float ulSheenD = abs(length(n - vec2(0.18, -0.14)) - 0.94);
    float ulSheen = exp(-(ulSheenD * ulSheenD) / 0.0007)
                  * smoothstep(0.05, 0.65, n.y) * (1.0 - smoothstep(-0.20, 0.25, n.x));
    glass += cWhite * ulSheen * 0.40;

    vec2 urP = vec2(n.x - 0.46, n.y - 0.52);
    float urSpec = exp(-(urP.x * urP.x * 16.0 + urP.y * urP.y * 32.0));
    glass += cWhite * urSpec * 0.26;

    // 5. Crisp double-edge steel-slate / blue-gray Fresnel rim ring
    float obD = (nr - 0.978) * 62.0;
    float ibD = (nr - 0.930) * 38.0;
    float outerRing = exp(-(obD * obD));
    float innerRing = exp(-(ibD * ibD));
    vec3 rimCol = mix(cSteelRim, cBloomCyan, 0.20 + 0.26 * uActive + uCmdPulse * 0.55);
    glass += cBevelDark * softRim * 0.42;
    glass += rimCol * (outerRing * 0.80 + innerRing * (0.34 + 0.20 * clamp(n.y, -0.3, 1.0)));

    // Gentle filmic roll-off preserving luminous silk glow without clipping harshly
    glass = glass / (1.0 + glass * 0.24);

    // Rich translucent smoked-glass alpha
    float lum = clamp(max(aurora.r, max(aurora.g, aurora.b)) * innerClip, 0.0, 1.0);
    float bodyAlpha = mix(0.78, 0.95, fresnel * 0.86 + outerRing * 0.55);
    bodyAlpha = max(bodyAlpha, clamp(lum * 0.88, 0.0, 0.99));

    float sAlpha = clamp(bodyAlpha, 0.0, 1.0) * sphereMask;
    outCol = mix(outCol, glass, sAlpha);
    outAlpha = clamp(outAlpha * (1.0 - sAlpha) + sAlpha, 0.0, 1.0);
  }

  // Subtle calm breathing pinpoint aura dot on top-right rim when Wake Word Standby is armed
  if (uWakeStandby > 0.01 && uActive < 0.5 && uDownloading < 0.05) {
    float breatheDot = 0.55 + 0.45 * sin(uTime * 2.1);
    vec2 dotPos = vec2(sin(0.78), cos(0.78)) * (rad * 1.01);
    float dd = length(p - dotPos);
    float dotCore = exp(-(dd * dd) / 0.00048) * uWakeStandby * breatheDot;
    float dotHalo = exp(-(dd * dd) / 0.0032) * uWakeStandby * breatheDot * 0.55;
    outCol += cWhite * dotCore + priRibbon * dotHalo;
    outAlpha = clamp(outAlpha + dotCore + dotHalo, 0.0, 1.0);
  }

  // Sleek circular progress ring hugging orb perimeter during model download
  if (uDownloading > 0.01 || uLoading > 0.01) {
    float ringR = min(0.88, rad + 0.088);
    float ringDist = abs(r - ringR);
    float rd1 = ringDist / 0.016;
    float rd2 = ringDist / 0.042;
    float rd3 = ringDist / 0.010;
    float track = exp(-(rd1 * rd1));
    float ang = atan(p.x, p.y);
    float normAng = fract(ang / 6.28318530718 + 1.0);

    if (uDownloading > 0.01) {
      float tAlpha = track * 0.50 * uDownloading;
      outCol = mix(outCol, cSmokedBody * 1.4, tAlpha);
      outAlpha = max(outAlpha, tAlpha);

      float prog = clamp(uProgress, 0.02, 1.0);
      float arcMask = 1.0 - smoothstep(prog - 0.008, prog + 0.008, normAng);
      float arcGlow = exp(-(rd2 * rd2)) * arcMask * 0.44 * uDownloading;
      float arcCore = exp(-(rd1 * rd1)) * arcMask * uDownloading;
      vec3 arcCol = mix(priRibbon, cWhite, exp(-(rd3 * rd3)) * 0.55);
      outCol += priRibbon * arcGlow + arcCol * arcCore;
      outAlpha = clamp(outAlpha + arcGlow + arcCore, 0.0, 1.0);

      float tipAng = prog * 6.28318530718;
      vec2 tipPos = vec2(sin(tipAng), cos(tipAng)) * ringR;
      float tipDot = exp(-dot(p - tipPos, p - tipPos) * 850.0) * uDownloading;
      outCol += cWhite * tipDot;
      outAlpha = clamp(outAlpha + tipDot, 0.0, 1.0);
    } else if (uLoading > 0.01) {
      float spin = fract(normAng - uTime * 0.65);
      float arcMask = smoothstep(0.55, 0.98, spin) * (1.0 - smoothstep(0.98, 1.0, spin));
      float arcCore = exp(-(rd1 * rd1)) * arcMask * 0.88 * uLoading;
      outCol += priRibbon * arcCore;
      outAlpha = clamp(outAlpha + arcCore, 0.0, 1.0);
    }
  }

  fragColor = vec4(clamp(outCol, 0.0, 1.0) * outAlpha, outAlpha);
}
`;

function asymmetricLpf(
  current: number,
  target: number,
  dt: number,
  attack60: number,
  release60: number
): number {
  const base = target > current ? attack60 : release60;
  const alpha = 1 - Math.pow(1 - base, dt * 60);
  return current + (target - current) * alpha;
}

export class TitanOrbRenderer {
  private canvas: HTMLCanvasElement;
  private gl: WebGL2RenderingContext | null = null;
  private ctx2d: CanvasRenderingContext2D | null = null;
  private program: WebGLProgram | null = null;
  private vao: WebGLVertexArrayObject | null = null;
  private uniforms: Record<string, WebGLUniformLocation | null> = {};

  private phase: OrbPhase = "idle";
  private targetAudio: AudioLevel = { rms: 0, low: 0, mid: 0, high: 0 };

  private wavePhase = 0;
  private envLpf = 0;
  private envSpring = 0;
  private envVel = 0;

  private hoverTarget = 0;
  private hoverSmooth = 0;
  private wakeStandbyTarget = 0;
  private wakeStandbySmooth = 0;
  private activeSmooth = 0;
  private finalizingSmooth = 0;
  private errorSmooth = 0;
  private cmdPulse = 0;
  private langTarget = 0;
  private langSmooth = 0;
  private downloadSmooth = 0;
  private loadingSmooth = 0;
  private progressTarget = 0;
  private progressSmooth = 0;
  private orbTargetSize = 48;
  private orbSmoothSize = 48;
  private canvasLogicalSize = 128;

  private rafId: number | null = null;
  private startTs = performance.now();
  private lastTs = performance.now();
  private contextLost = false;

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas;
    canvas.addEventListener("webglcontextlost", (e) => {
      e.preventDefault();
      this.contextLost = true;
      this.gl = null;
      this.program = null;
      this.vao = null;
    });
    canvas.addEventListener("webglcontextrestored", () => {
      this.contextLost = false;
      if (!this.initWebGL2()) {
        this.ctx2d = canvas.getContext("2d");
      }
      this.resize();
    });
    if (!this.initWebGL2()) {
      console.warn("WebGL2 unavailable; falling back to Canvas2D orb renderer");
      this.ctx2d = canvas.getContext("2d");
    }
    this.resize();
  }

  private initWebGL2(): boolean {
    const gl = this.canvas.getContext("webgl2", {
      alpha: true,
      antialias: true,
      premultipliedAlpha: true,
      powerPreference: "low-power",
    });
    if (!gl) return false;

    const compile = (type: number, src: string): WebGLShader | null => {
      const s = gl.createShader(type);
      if (!s) return null;
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
        console.error("Orb shader compile error:", gl.getShaderInfoLog(s));
        gl.deleteShader(s);
        return null;
      }
      return s;
    };

    const vs = compile(gl.VERTEX_SHADER, VERTEX_SHADER);
    const fs = compile(gl.FRAGMENT_SHADER, FRAGMENT_SHADER);
    if (!vs || !fs) return false;

    const prog = gl.createProgram();
    if (!prog) return false;
    gl.attachShader(prog, vs);
    gl.attachShader(prog, fs);
    gl.linkProgram(prog);
    gl.deleteShader(vs);
    gl.deleteShader(fs);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
      console.error("Orb shader link error:", gl.getProgramInfoLog(prog));
      gl.deleteProgram(prog);
      return false;
    }

    const vao = gl.createVertexArray();
    gl.useProgram(prog);
    gl.bindVertexArray(vao);

    for (const name of [
      "uTime",
      "uPhase",
      "uActive",
      "uHover",
      "uWakeStandby",
      "uEnv",
      "uFinalizing",
      "uError",
      "uCmdPulse",
      "uLangMix",
      "uDownloading",
      "uLoading",
      "uProgress",
      "uRadius",
    ]) {
      this.uniforms[name] = gl.getUniformLocation(prog, name);
    }

    this.gl = gl;
    this.program = prog;
    this.vao = vao;
    return true;
  }

  public setSizes(orbLogical: number, canvasLogical = 128): void {
    this.orbTargetSize = Math.max(32, Math.min(84, orbLogical));
    this.canvasLogicalSize = Math.max(64, canvasLogical);
  }

  public resize(): void {
    const logical = this.canvasLogicalSize;
    const dpr = Math.min(window.devicePixelRatio || 1, 3);
    this.canvas.style.width = `${logical}px`;
    this.canvas.style.height = `${logical}px`;
    const w = Math.max(1, Math.round(logical * dpr));
    const h = Math.max(1, Math.round(logical * dpr));
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    if (this.gl) {
      this.gl.viewport(0, 0, w, h);
    }
  }

  public setPhase(phase: OrbPhase): void {
    this.phase = phase;
  }

  public setAudio(level: AudioLevel): void {
    this.targetAudio = level;
  }

  public setHover(hovered: boolean): void {
    this.hoverTarget = hovered ? 1 : 0;
  }

  public setWakeStandby(active: boolean): void {
    this.wakeStandbyTarget = active ? 1 : 0;
  }

  public triggerCommandPulse(): void {
    this.cmdPulse = 1.0;
  }

  public setEnglishMode(isEn: boolean): void {
    this.langTarget = isEn ? 1.0 : 0.0;
  }

  public setDownloadProgress(progress: number): void {
    this.progressTarget = Math.max(0, Math.min(1, progress));
  }

  public start(): void {
    if (this.rafId !== null) return;
    this.lastTs = performance.now();
    const tick = (now: number) => {
      const dt = Math.min(0.05, Math.max(0.001, (now - this.lastTs) / 1000));
      this.lastTs = now;
      this.step(dt);
      this.render((now - this.startTs) / 1000);
      this.rafId = requestAnimationFrame(tick);
    };
    this.rafId = requestAnimationFrame(tick);
  }

  public stop(): void {
    if (this.rafId !== null) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
  }

  private step(dt: number): void {
    const lerp = (cur: number, target: number, rate: number) =>
      cur + (target - cur) * (1 - Math.exp(-rate * dt));

    const isListening = this.phase === "listening";
    const isFinalizing = this.phase === "finalizing";
    const isError = this.phase === "error";
    const isDownloading = this.phase === "downloading";
    const isLoading = this.phase === "loading";

    this.activeSmooth = lerp(this.activeSmooth, isListening ? 1 : 0, isListening ? 6.5 : 4.2);
    this.langSmooth = lerp(this.langSmooth, this.langTarget, 6.5);
    this.wakeStandbySmooth = lerp(this.wakeStandbySmooth, this.wakeStandbyTarget, 5.0);
    this.orbSmoothSize = lerp(this.orbSmoothSize, this.orbTargetSize, 16.0);
    this.finalizingSmooth = lerp(this.finalizingSmooth, isFinalizing ? 1 : 0, 8.0);
    this.errorSmooth = lerp(this.errorSmooth, isError ? 1 : 0, 6.5);
    this.downloadSmooth = lerp(this.downloadSmooth, isDownloading ? 1 : 0, 7.5);
    this.loadingSmooth = lerp(this.loadingSmooth, isLoading ? 1 : 0, 7.5);
    this.hoverSmooth = lerp(this.hoverSmooth, this.hoverTarget, 8.5);
    this.progressSmooth = lerp(this.progressSmooth, this.progressTarget, 7.0);
    this.cmdPulse = this.cmdPulse * Math.exp(-4.8 * dt);

    // Calm, hypnotic horizontal drift strictly decoupled from voice frequency (<= +14% when speaking)
    const driftSpeed = 0.48 * (1.0 + 0.14 * this.activeSmooth);
    this.wavePhase += dt * driftSpeed;

    // Asymmetric envelope follower (attack ~0.10, release ~0.045) + critically damped spring
    const rawRms = isListening ? Math.max(0, Math.min(1, this.targetAudio.rms)) : 0;
    const shaped = Math.pow(rawRms, 0.78);
    this.envLpf = asymmetricLpf(this.envLpf, shaped, dt, 0.10, 0.045);

    const stiffness = 56.0;
    const damping = 15.0;
    const accel = stiffness * (this.envLpf - this.envSpring) - damping * this.envVel;
    this.envVel += accel * dt;
    this.envSpring = Math.max(0, Math.min(1, this.envSpring + this.envVel * dt));
  }

  private getSphereNdcRadius(): number {
    const radiusPx = this.orbSmoothSize / 2.0;
    const halfViewportPx = Math.max(this.canvasLogicalSize, 1) / 2.0;
    const base = Math.min(0.68, Math.max(0.24, radiusPx / halfViewportPx));
    return base * (1.0 + 0.06 * this.activeSmooth);
  }

  private render(timeSec: number): void {
    if (this.contextLost) return;
    const rad = this.getSphereNdcRadius();

    if (this.gl && this.program && this.vao) {
      const gl = this.gl;
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.useProgram(this.program);
      gl.bindVertexArray(this.vao);
      gl.uniform1f(this.uniforms.uTime, timeSec);
      gl.uniform1f(this.uniforms.uPhase, this.wavePhase);
      gl.uniform1f(this.uniforms.uActive, this.activeSmooth);
      gl.uniform1f(this.uniforms.uHover, this.hoverSmooth);
      gl.uniform1f(this.uniforms.uWakeStandby, this.wakeStandbySmooth);
      gl.uniform1f(this.uniforms.uEnv, this.envSpring);
      gl.uniform1f(this.uniforms.uFinalizing, this.finalizingSmooth);
      gl.uniform1f(this.uniforms.uError, this.errorSmooth);
      gl.uniform1f(this.uniforms.uCmdPulse, this.cmdPulse);
      gl.uniform1f(this.uniforms.uLangMix, this.langSmooth);
      gl.uniform1f(this.uniforms.uDownloading, this.downloadSmooth);
      gl.uniform1f(this.uniforms.uLoading, this.loadingSmooth);
      gl.uniform1f(this.uniforms.uProgress, this.progressSmooth);
      gl.uniform1f(this.uniforms.uRadius, rad);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      return;
    }

    if (this.ctx2d) {
      this.renderCanvas2D(this.ctx2d, rad);
    }
  }

  private renderCanvas2D(ctx: CanvasRenderingContext2D, radNdc: number): void {
    const w = this.canvas.width;
    const h = this.canvas.height;
    const cx = w / 2;
    const cy = h / 2;
    const r = Math.min(w, h) * 0.5 * radNdc;

    ctx.clearRect(0, 0, w, h);

    ctx.save();
    ctx.beginPath();
    ctx.arc(cx, cy, r, 0, Math.PI * 2);
    ctx.clip();

    const body = ctx.createRadialGradient(cx, cy - r * 0.25, r * 0.08, cx, cy, r);
    body.addColorStop(0, "rgba(12, 27, 36, 0.84)");
    body.addColorStop(1, "rgba(6, 15, 21, 0.96)");
    ctx.fillStyle = body;
    ctx.fillRect(cx - r, cy - r, r * 2, r * 2);

    ctx.globalCompositeOperation = "lighter";
    const ph = this.wavePhase;
    const crest = 0.95 + this.activeSmooth * (0.2 + this.envSpring * 0.8);
    const curves = [
      { color: "#0A8F86", freq: 3.65, mul: 0.72, shift: 0.95, amp: 0.185, lw: 0.08 },
      { color: "#12D6B8", freq: 4.55, mul: -0.85, shift: 0.35, amp: 0.215, lw: 0.05 },
      { color: "#2DE2E6", freq: 5.20, mul: 0.64, shift: -1.1, amp: 0.135, lw: 0.035 },
      { color: "#FFFFFF", freq: Math.PI, mul: 0.0, shift: 0.0, amp: 0.078, lw: 0.018 },
    ];
    for (const L of curves) {
      ctx.beginPath();
      for (let i = 0; i <= 64; i++) {
        const u = (i / 64) * 2 - 1;
        const t = 1 - u * u;
        const y = cy + Math.sin(u * L.freq + ph * L.mul + L.shift) * r * L.amp * crest * Math.max(0.08, t);
        const x = cx + u * r;
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.strokeStyle = L.color;
      ctx.lineWidth = Math.max(1, r * L.lw);
      ctx.stroke();
    }
    ctx.restore();

    ctx.strokeStyle = "rgba(143, 168, 184, 0.72)";
    ctx.lineWidth = Math.max(1.2, r * 0.04);
    ctx.beginPath();
    ctx.arc(cx, cy, r * 0.98, 0, Math.PI * 2);
    ctx.stroke();
  }
}
