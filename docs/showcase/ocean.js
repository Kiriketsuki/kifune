// The sky and the ocean share a pinhole camera. The hull and wave grid share a depth buffer.
function createOcean(canvas) {
  const gl = canvas.getContext("webgl", {
    alpha: false,
    antialias: true,
    powerPreference: "high-performance",
  });
  if (!gl) throw Error("WebGL is unavailable in this browser.");
  const camera = `
 uniform vec3 eye,right,up,forward;
 uniform float aspect,clock,storm,day,seed,release,work;
 vec4 project(vec3 p){
   vec3 d=p-eye;float z=dot(d,forward);
   return vec4(dot(d,right)*1.72/aspect,dot(d,up)*1.72,z*1.0004-.10002,z);
 }
 float swell(vec2 p){
   return (.16*sin(p.x*1.21+p.y*.85+clock*1.17)+.095*sin(p.y*1.8-clock*1.36)+.06*sin(p.x*2.5-p.y*.67+clock*.82))*(1.+storm*1.2);
 }`;
  const functions = `
 float hash(vec2 p){return fract(sin(dot(p,vec2(127.1,311.7)))*43758.5453);}
 float noise(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+1.),f.x),f.y);}
 float fb(vec2 p){return noise(p)*.52+noise(2.07*p)*.27+noise(4.31*p)*.14+noise(8.7*p)*.07;}
 const vec3 gold=vec3(.99,.77,.49),mint=vec3(.64,.85,.79);
 `;
  const skyVert =
    "attribute vec2 point;varying vec2 uv;void main(){uv=point;gl_Position=vec4(point,.99999,1.);}";
  const skyFrag =
    `precision highp float;varying vec2 uv;` +
    camera +
    functions +
    `
 void main(){
 vec3 ray=normalize(forward+right*uv.x*aspect/1.72+up*uv.y/1.72);
 vec2 dome=ray.xy/max(.18,-ray.z);
 vec3 zen=mix(vec3(.025,.065,.117),vec3(.13,.34,.42),day);
 vec3 haze=mix(vec3(.29,.39,.42),vec3(.91,.70,.48),day);
 zen=mix(zen,vec3(.11,.095,.17),storm*.8);
 vec3 col=mix(haze,zen,smoothstep(-.025,.54,dome.y));
 vec2 sun=dome-vec2(.28,.27);float radius=.123,dist=length(sun);
 vec3 light=mix(vec3(.79,.91,.84),gold,day);
 col+=light*.15*exp(-5.*dist);
 col=mix(col,light*(.94+.06*sin(gl_FragCoord.y*1.6)),1.-smoothstep(radius-.001,radius,dist));
 col+=light*.48*(1.-smoothstep(.0004,.0015,abs(dist-radius-.012)));
 vec2 stars=dome*265.;col+=mint*step(.992,hash(floor(stars)))*(1.-smoothstep(.01,.32,length(fract(stars)-.5)))*(1.-day*.88);
 vec3 skyPoint=eye+ray*((-56.-eye.z)/min(-.05,ray.z));
 vec2 q=(skyPoint.xy-vec2(12.,10.8))/42.;
 float n=fb(q*16.+vec2(-clock*.072,seed));
 float field=-2.;
 for(int i=0;i<11;i++){
   float k=float(i),x=(k-5.)*.067;
   vec2 center=vec2(x,.045*sin(k*1.18+seed)+.038*sin(k*.6));
   field=max(field,.085+.067*hash(vec2(k,seed))-length((q-center)*vec2(.89,1.)));
 }
 float d=field+(n-.50)*.14-release*(.16+.28*fb(q*12.+clock*.03));
 vec3 lit=mix(vec3(.64,.78,.76),vec3(1.,.86,.65),day);
 vec3 body=mix(vec3(.11,.23,.29),lit,clamp(.45+q.y*2.8+(n-.5)*2.3,0.,1.));
 body*=.72+.28*smoothstep(.02,.3,fract(d*98.+n*2.));
 col=mix(col,body*(1.-storm*.32),smoothstep(-.001,.001,d));
 col+=light*.64*(1.-smoothstep(.0006,.0028,abs(d)));
 float rain=step(.958,fract(q.x*175.+q.y*(4.+storm*23.)))*step(.55,fract(q.y*27.+clock*2.));
 col+=mint*rain*.31*max(storm,work)*(1.-smoothstep(.18,.37,abs(q.x)))*(1.-smoothstep(-.14,-.03,q.y))*smoothstep(-.52,-.31,q.y);
 if(storm>.5){
   float wind=fract((dome.x+dome.y*.37)*175.+clock*1.4);
   col+=mint*.19*step(.96,wind)*smoothstep(.28,.75,noise(vec2(floor(dome.x*175.),dome.y*48.+clock*5.)));
   float pulse=pow(max(0.,sin(clock*.97)),24.);
   float bolt=abs(q.x-.18-.04*q.y-.028*abs(fract(q.y*12.)-.5));
   col+=vec3(.82,.80,.94)*pulse*(.09+(1.-smoothstep(.0007,.003,bolt))*step(q.y,-.06)*step(-.32,q.y));
 }
 gl_FragColor=vec4(col+(hash(gl_FragCoord.xy)-.5)*.024,1.);
 }`;
  const seaVert =
    "attribute vec2 point;varying vec3 world;" +
    camera +
    `
 void main(){float depth=.15+pow(point.y,2.)*139.;vec2 h=normalize(forward.xz);
 world.xz=eye.xz+h*depth+vec2(-h.y,h.x)*point.x*(depth*aspect+.9);
 world.y=swell(world.xz);gl_Position=project(world);}`;
  const seaFrag =
    "precision highp float;varying vec3 world;" +
    camera +
    functions +
    `
 void main(){
 vec2 p=world.xz;float dist=length(world-eye);
 float ridges=sin(p.x*1.21+p.y*.85+clock*1.17)+.6*sin(p.y*1.8-clock*1.36);
 float grain=fb(p*.93+clock*.06);
 float lines=fract(p.y*2.6+p.x*.32+ridges*.68+grain*2.1-clock*.19);
 float crest=smoothstep(.68,.97,lines)*smoothstep(-.73,1.25,ridges+grain*.7);
 float gleam=exp(-abs((world.x-eye.x)/max(.5,eye.z-world.z)-.28)*4.);
 vec3 base=mix(vec3(.022,.095,.135),vec3(.062,.224,.25),day);
 vec3 col=base+mint*(.047+world.y*.11+grain*.075);
 col+=mix(mint,gold,day*gleam)*crest*(.38+.49*gleam)*exp(-dist*.024);
 col+=gold*day*gleam*.11;
 col=mix(col,mix(vec3(.28,.38,.40),vec3(.69,.61,.46),day),smoothstep(21.,133.,dist)*.89);
 gl_FragColor=vec4(col,1.);}
 `;
  const hullVert =
    "attribute vec3 point,color;varying vec3 pigment;uniform vec2 vessel;" +
    camera +
    `
 void main(){float roll=sin(clock*1.17+vessel.x)*(.06+storm*.07);
 vec3 p=point;p.xy=mat2(cos(roll),sin(roll),-sin(roll),cos(roll))*p.xy;
 p.xz=mat2(.978,.208,-.208,.978)*p.xz+vessel;
 p.y+=swell(vessel);gl_Position=project(p);pigment=color;}`;
  const hullFrag =
    "precision mediump float;varying vec3 pigment;void main(){gl_FragColor=vec4(pigment,1.);}";
  function program(v, f) {
    const result = gl.createProgram();
    for (const [type, source] of [
      [gl.VERTEX_SHADER, v],
      [gl.FRAGMENT_SHADER, f],
    ]) {
      const s = gl.createShader(type);
      gl.shaderSource(s, source);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw Error(gl.getShaderInfoLog(s));
      gl.attachShader(result, s);
    }
    gl.linkProgram(result);
    if (!gl.getProgramParameter(result, gl.LINK_STATUS)) throw Error(gl.getProgramInfoLog(result));
    const uniforms = {};
    for (const name of [
      "eye",
      "up",
      "right",
      "forward",
      "aspect",
      "clock",
      "storm",
      "day",
      "seed",
      "release",
      "work",
      "vessel",
    ])
      uniforms[name] = gl.getUniformLocation(result, name);
    return {
      id: result,
      uniforms,
      point: gl.getAttribLocation(result, "point"),
      color: gl.getAttribLocation(result, "color"),
    };
  }
  function buffer(values, index = false) {
    const b = gl.createBuffer(),
      kind = index ? gl.ELEMENT_ARRAY_BUFFER : gl.ARRAY_BUFFER;
    gl.bindBuffer(kind, b);
    gl.bufferData(kind, index ? new Uint16Array(values) : new Float32Array(values), gl.STATIC_DRAW);
    return b;
  }
  const sky = program(skyVert, skyFrag),
    sea = program(seaVert, seaFrag),
    hull = program(hullVert, hullFrag);
  const screen = buffer([-1, -1, 3, -1, -1, 3]),
    grid = [],
    indices = [],
    nx = 144,
    ny = 140;
  for (let j = 0; j <= ny; j++)
    for (let i = 0; i <= nx; i++) {
      grid.push((2 * i) / nx - 1, j / ny);
      const a = j * (nx + 1) + i,
        b = a + nx + 1;
      if (j < ny && i < nx) indices.push(a, b, a + 1, a + 1, b, b + 1);
    }
  const mesh = buffer(grid),
    elements = buffer(indices, true),
    wood = [];
  function quad(a, b, c, d, col) {
    for (const v of [a, b, c, a, c, d]) wood.push(...v, ...col);
  }
  // Cross sections taper toward both stems. Each strake has its own stain.
  const spans = [
    [-1.65, 0.035, 0.42],
    [-1.18, 0.43, 0.14],
    [-0.63, 0.58, 0.04],
    [0.69, 0.57, 0.045],
    [1.22, 0.36, 0.18],
    [1.68, 0.025, 0.52],
  ];
  const stains = [
    [0.32, 0.18, 0.12],
    [0.52, 0.29, 0.15],
    [0.65, 0.38, 0.19],
    [0.82, 0.55, 0.29],
    [0.32, 0.18, 0.12],
    [0.94, 0.71, 0.4],
  ];
  function plank([x, w, rise], j, side) {
    return [x, -0.27 + rise + j * 0.116, side * w * (0.53 + j * 0.09)];
  }
  for (let i = 1; i < spans.length; i++) {
    for (let j = 0; j < 6; j++)
      for (const side of [-1, 1])
        quad(
          plank(spans[i - 1], j, side),
          plank(spans[i], j, side),
          plank(spans[i], j + 1, side),
          plank(spans[i - 1], j + 1, side),
          stains[j],
        );
    quad(
      plank(spans[i - 1], 6, 1),
      plank(spans[i], 6, 1),
      plank(spans[i], 6, -1),
      plank(spans[i - 1], 6, -1),
      [0.38, 0.23, 0.14],
    );
  }
  function pole(x, y, z, w, h, d, color) {
    const ring = [
      [x - w, z - d],
      [x + w, z - d],
      [x + w, z + d],
      [x - w, z + d],
    ];
    ring.forEach(([a, b], i) => {
      const [c, e] = ring[(i + 1) % 4];
      quad(
        [a, y, b],
        [c, y, e],
        [c, y + h, e],
        [a, y + h, b],
        color.map((v) => v * (0.78 + 0.07 * i)),
      );
    });
  }
  pole(-0.15, 0.4, 0, 0.048, 2.23, 0.047, [0.51, 0.33, 0.19]);
  const sail = (u, v) => [
    -1.02 + u * (2.06 - v * 0.27) + v * 0.09,
    0.7 + v * 1.56 + 0.27 * u,
    0.12 + 0.32 * Math.sin(u * Math.PI) * Math.sin(v * Math.PI),
  ];
  for (let j = 0; j < 9; j++)
    for (let i = 0; i < 15; i++) {
      const u = i / 15,
        v = j / 9,
        shade = 0.9 + 0.08 * Math.sin(u * 4) - 0.04 * (j % 3 === 0);
      const base =
        (j === 5 && i === 8) || (j === 4 && i >= 7 && i <= 9) || (j === 3 && i === 7)
          ? [0.34, 0.45, 0.42]
          : [1, 0.9, 0.68];
      quad(
        sail(u, v),
        sail((i + 1) / 15, v),
        sail((i + 1) / 15, (j + 1) / 9),
        sail(u, (j + 1) / 9),
        base.map((a) => a * shade),
      );
    }
  quad([-0.15, 2.65, 0], [-0.16, 2.41, 0], [-0.8, 2.49, 0.09], [-0.77, 2.51, 0.09], [0.88, 0.44, 0.24]);
  const boat = buffer(wood);
  function norm(v) {
    const n = Math.hypot(...v);
    return v.map((x) => x / n);
  }
  function draw({ run, index, phase, p, time, approach, scale }) {
    const w = Math.round(canvas.clientWidth * scale),
      h = Math.round(canvas.clientHeight * scale);
    if (!w || !h) return;
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    gl.viewport(0, 0, w, h);
    gl.clear(gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    const s = p * p * (3 - 2 * p),
      day = Math.max(0, Math.min(1, Math.sin(((run.hour - 6) * Math.PI) / 12) * 2 + 0.45));
    const aspect = w / h;
    const vessel = [2.1 + 0.24 * (phase + p), -0.42 * (phase + p)];
    const eye =
      phase === 0
        ? [-1.3 + 3.1 * s, 2.95 - 1.75 * s, 11.6 - 6.2 * s]
        : phase === 1
          ? [1.8 + 1.25 * s, 1.2 + 0.7 * s, 5.4 + 2.9 * s]
          : [3.05 - 6.2 * s, 1.9 + 11 * s, 8.3 + 9.2 * s];
    eye[0] += approach * 6;
    eye[1] += approach * 17;
    eye[2] += approach * 11;
    const target = [
      vessel[0] - aspect * (eye[2] - vessel[1]) * 0.16,
      0.9 + (phase === 2 ? s * 0.7 : 0),
      vessel[1],
    ];
    const f = norm(target.map((x, i) => x - eye[i])),
      r = norm([-f[2], 0, f[0]]),
      u = [-r[2] * f[1], r[2] * f[0] - r[0] * f[2], r[0] * f[1]];
    function use(shader, buf, n, stride = 0) {
      gl.useProgram(shader.id);
      const L = shader.uniforms;
      for (const [key, v] of [
        ["eye", eye],
        ["forward", f],
        ["right", r],
        ["up", u],
      ])
        gl.uniform3fv(L[key], v);
      for (const [key, v] of [
        ["clock", time],
        ["aspect", aspect],
        ["day", day],
        ["storm", +run.storm],
        ["seed", index + 3],
        ["release", phase === 2 ? s : 0],
        ["work", +(phase === 1)],
      ])
        gl.uniform1f(L[key], v);
      gl.bindBuffer(gl.ARRAY_BUFFER, buf);
      gl.enableVertexAttribArray(shader.point);
      gl.vertexAttribPointer(shader.point, n, gl.FLOAT, false, stride, 0);
    }
    use(sky, screen, 2);
    gl.disable(gl.DEPTH_TEST);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.enable(gl.DEPTH_TEST);
    use(sea, mesh, 2);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, elements);
    gl.drawElements(gl.TRIANGLES, indices.length, gl.UNSIGNED_SHORT, 0);
    use(hull, boat, 3, 24);
    gl.uniform2fv(hull.uniforms.vessel, vessel);
    gl.enableVertexAttribArray(hull.color);
    gl.vertexAttribPointer(hull.color, 3, gl.FLOAT, false, 24, 12);
    gl.drawArrays(gl.TRIANGLES, 0, wood.length / 6);
    gl.disableVertexAttribArray(hull.color);
  }
  return draw;
}
