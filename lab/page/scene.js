// The two homes, drawn once in SVG and then only changed: every copy of every keepsake sits on
// the place that holds it. A token shows the truth (is the file there, whole?) and a small light
// shows what the archive believes. When the two disagree, the archive has not noticed yet.

const NS = "http://www.w3.org/2000/svg";

/** Where each place keeps its tokens, and its middle for flashes. */
export const SPOTS = [
  { x: 146, y: 324, cx: 186, cy: 350 },
  { x: 244, y: 324, cx: 284, cy: 350 },
  { x: 521, y: 346, cx: 560, cy: 372 },
  { x: 941, y: 330, cx: 980, cy: 356 },
];
/** Where a keepsake comes from when it is first handed over: the front step. */
const DOORSTEP = { x: 600, y: 610 };

function tokenAt(place, n) {
  const spot = SPOTS[place];
  const i = n - 1;
  return { x: spot.x + (i % 3) * 27, y: spot.y + Math.floor(i / 3) * 28 };
}

export const ICONS = {
  photo: `<rect x="2" y="4" width="20" height="16" rx="1.5" fill="#f6efe0"/><rect x="4" y="6" width="16" height="11" fill="var(--k)"/><path d="M4 17l5-6 4 4 2-2 5 4z" fill="#2b3a5c" opacity=".75"/><circle cx="16" cy="9" r="1.6" fill="#fff6d8"/>`,
  letter: `<rect x="2" y="5" width="20" height="14" rx="1.2" fill="var(--k)"/><path d="M2.5 6l9.5 7 9.5-7" fill="none" stroke="#8a6d3b" stroke-width="1.4"/><circle cx="17.5" cy="15" r="2" fill="#c0392b"/>`,
  cassette: `<rect x="1.5" y="5" width="21" height="14" rx="1.6" fill="var(--k)"/><rect x="5" y="8" width="14" height="6" rx="1" fill="#f6efe0"/><circle cx="8.5" cy="11" r="1.8" fill="#2b2b2b"/><circle cx="15.5" cy="11" r="1.8" fill="#2b2b2b"/><path d="M6 19l2-3h8l2 3" fill="#00000033"/>`,
  reel: `<circle cx="12" cy="12" r="10" fill="var(--k)"/><circle cx="12" cy="12" r="2" fill="#1d2a44"/><circle cx="12" cy="6.2" r="2.2" fill="#1d2a44"/><circle cx="12" cy="17.8" r="2.2" fill="#1d2a44"/><circle cx="6.2" cy="12" r="2.2" fill="#1d2a44"/><circle cx="17.8" cy="12" r="2.2" fill="#1d2a44"/>`,
  book: `<rect x="4" y="3" width="16" height="18" rx="1.2" fill="var(--k)"/><rect x="4" y="3" width="3" height="18" fill="#00000030"/><rect x="9" y="7" width="8" height="2" fill="#f6efe0" opacity=".8"/><rect x="9" y="11" width="6" height="1.4" fill="#f6efe0" opacity=".6"/>`,
  vinyl: `<circle cx="12" cy="12" r="10.5" fill="#15151a"/><circle cx="12" cy="12" r="7.5" fill="none" stroke="#33333d" stroke-width=".8"/><circle cx="12" cy="12" r="5.5" fill="none" stroke="#33333d" stroke-width=".8"/><circle cx="12" cy="12" r="3.6" fill="var(--k)"/><circle cx="12" cy="12" r=".9" fill="#15151a"/>`,
};

function stars() {
  let out = "";
  let seed = 7;
  const next = () => {
    seed = (seed * 16807) % 2147483647;
    return seed / 2147483647;
  };
  for (let i = 0; i < 70; i += 1) {
    const x = Math.round(next() * 1200);
    const y = Math.round(next() * 200);
    const r = (next() * 1.3 + 0.4).toFixed(1);
    const d = (next() * 4).toFixed(1);
    out += `<circle class="star" cx="${x}" cy="${y}" r="${r}" style="animation-delay:-${d}s"/>`;
  }
  return out;
}

function snow() {
  let out = "";
  let seed = 11;
  const next = () => {
    seed = (seed * 48271) % 2147483647;
    return seed / 2147483647;
  };
  for (let i = 0; i < 90; i += 1) {
    const x = Math.round(next() * 1200);
    const r = (next() * 2 + 0.8).toFixed(1);
    const dur = (next() * 6 + 6).toFixed(1);
    const delay = (next() * 12).toFixed(1);
    out += `<circle class="flake" cx="${x}" cy="-10" r="${r}" style="animation-duration:${dur}s;animation-delay:-${delay}s"/>`;
  }
  return out;
}

function tokens(place, keepsakes) {
  return keepsakes
    .map((k) => {
      const { x, y } = tokenAt(place, k.n);
      return `<g class="tok" data-n="${k.n}" data-place="${place}" data-truth="none" data-belief="none" transform="translate(${x} ${y})" style="--k:${k.hue}">
        <title>${k.short}</title>
        <rect class="slot" x="-1" y="-1" width="26" height="26" rx="5"/>
        <g class="icon">${ICONS[k.icon]}</g>
        <path class="crack" d="M5 3l5 7-3 3 6 8M14 2l-2 6 5 3"/>
        <rect class="static" x="1" y="1" width="22" height="22" rx="3"/>
        <circle class="ring" cx="12" cy="12" r="15"/>
        <circle class="belief" cx="22" cy="2" r="3.6"/>
      </g>`;
    })
    .join("");
}

function markup(keepsakes) {
  const defs = `<defs>
    <linearGradient id="sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" class="sky-top"/><stop offset="1" class="sky-low"/></linearGradient>
    <radialGradient id="lamp" cx=".5" cy=".3" r=".7"><stop offset="0" stop-color="#ffd98a" stop-opacity=".55"/><stop offset="1" stop-color="#ffd98a" stop-opacity="0"/></radialGradient>
    <linearGradient id="water" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#4f8fc0" stop-opacity=".85"/><stop offset="1" stop-color="#1d3f66" stop-opacity=".95"/></linearGradient>
    <filter id="glow" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="3"/></filter>
  </defs>`;
  const sky = `<rect class="sky" width="1200" height="600" fill="url(#sky)"/>
    <g class="stars">${stars()}</g>
    <g class="moon"><circle cx="770" cy="92" r="30"/><circle class="moon-bite" cx="783" cy="84" r="27"/></g>
    <path class="hills" d="M0 470 C120 420 220 440 330 455 S560 410 700 448 S930 420 1050 446 S1160 430 1200 440 V600 H0z"/>`;

  const house = `<g class="site" data-site="0">
    <path class="roof" d="M34 228 L370 82 L706 228z"/>
    <rect class="chimney" x="560" y="120" width="34" height="70"/>
    <g class="smoke" filter="url(#glow)"><circle cx="577" cy="112" r="9"/><circle cx="577" cy="112" r="11" style="animation-delay:-2s"/><circle cx="577" cy="112" r="8" style="animation-delay:-4s"/></g>
    <rect class="wall" x="58" y="222" width="624" height="300"/>
    <rect class="room" x="74" y="238" width="338" height="284"/>
    <rect class="room" x="428" y="238" width="238" height="284"/>
    <rect class="lamp-light" x="74" y="238" width="338" height="284" fill="url(#lamp)"/>
    <g class="lampshade"><path d="M232 238 v22"/><path class="shade" d="M214 260 h36 l-6 -14 h-24z"/></g>
    <text class="room-name" x="88" y="262">The study</text>
    <text class="room-name" x="442" y="262">The hall</text>

    <g class="device" data-place-group="computer">
      <rect class="desk" x="104" y="430" width="320" height="12" rx="2"/>
      <rect class="desk-leg" x="116" y="442" width="10" height="80"/>
      <rect class="desk-leg" x="402" y="442" width="10" height="80"/>
      <rect class="monitor" x="128" y="282" width="208" height="128" rx="6"/>
      <rect class="screen" x="136" y="290" width="192" height="112" rx="3"/>
      <rect class="stand" x="222" y="410" width="20" height="20"/>
      <rect class="tower" x="352" y="320" width="50" height="110" rx="4"/>
      <circle class="disk-light" cx="377" cy="410" r="3.5"/>
      <rect class="tower-slot" x="360" y="335" width="34" height="5" rx="1"/>
      <rect class="tower-slot" x="360" y="345" width="34" height="5" rx="1"/>
      <g class="window-folder" data-place="0"><rect class="folder" x="140" y="300" width="90" height="98" rx="3"/><text class="folder-name" x="146" y="314">Pictures</text></g>
      <g class="window-folder" data-place="1"><rect class="folder" x="238" y="300" width="86" height="98" rx="3"/><text class="folder-name" x="244" y="314">Backup</text></g>
      <path class="brace" d="M142 456 q0 8 8 8 h86 q8 0 10 8 q2 -8 10 -8 h60 q8 0 8 -8"/>
      <text class="brace-note" x="246" y="492" text-anchor="middle">two folders, one disk</text>
      <g class="dead-mark" data-dead="0"><path d="M150 300 l40 50 -20 10 40 40 M300 296 l-30 40 20 6 -26 50"/></g>
    </g>

    <g class="device" data-place-group="box">
      <rect class="shelf-board" x="462" y="410" width="190" height="10" rx="2"/>
      <rect class="nas" x="506" y="330" width="110" height="80" rx="8"/>
      <rect class="nas-face" x="514" y="338" width="94" height="64" rx="4"/>
      <circle class="nas-led" cx="596" cy="402" r="0"/>
      <circle class="disk-light" cx="610" cy="345" r="3"/>
      <path class="cable" id="cable-2" d="M612 396 C640 420 650 460 660 520"/>
      <g class="dead-mark" data-dead="2"><path d="M520 336 l30 30 -14 8 34 24 M600 334 l-20 26 12 4 -16 36"/></g>
      <g class="frame"><rect x="470" y="282" width="40" height="30" rx="2"/><path d="M474 306 l10-12 8 8 6-4 8 8z"/></g>
    </g>

    <g class="hall-window"><rect x="560" y="276" width="80" height="44" rx="3"/><path d="M600 276 v44 M560 298 h80"/></g>
    <rect class="flood" data-flood="0" x="74" y="522" width="592" height="0" fill="url(#water)"/>
    <rect class="door" x="636" y="436" width="30" height="86" rx="2"/>
  </g>`;

  const road = `<g class="road"><rect x="0" y="520" width="1200" height="80" class="ground"/>
    <path class="lamppost" d="M738 520 V400 q0 -14 14 -14 h10"/><circle class="lamp-glow" cx="764" cy="392" r="22" filter="url(#glow)"/><circle class="lamp-bulb" cx="764" cy="390" r="5"/>
    <text class="road-sign" x="738" y="560" text-anchor="middle">across town</text></g>`;

  const flat = `<g class="site" data-site="1">
    <rect class="wall" x="800" y="250" width="350" height="272"/>
    <rect class="parapet" x="790" y="240" width="370" height="14"/>
    <rect class="room" x="816" y="268" width="318" height="254"/>
    <rect class="lamp-light" x="816" y="268" width="318" height="254" fill="url(#lamp)"/>
    <text class="room-name" x="830" y="292">Gran's flat</text>
    <g class="flat-window"><rect x="1050" y="300" width="64" height="70" rx="3"/><path d="M1082 300 v70 M1050 335 h64"/></g>
    <g class="armchair"><rect x="1060" y="440" width="62" height="50" rx="10"/><rect x="1054" y="430" width="16" height="70" rx="6"/><rect x="1112" y="430" width="16" height="70" rx="6"/></g>
    <g class="device" data-place-group="drawer">
      <rect class="chest" x="880" y="402" width="160" height="120" rx="3"/>
      <rect class="drawer" x="888" y="412" width="144" height="30" rx="2"/>
      <rect class="drawer" x="888" y="448" width="144" height="30" rx="2"/>
      <rect class="drawer" x="888" y="484" width="144" height="30" rx="2"/>
      <circle class="knob" cx="960" cy="427" r="3"/><circle class="knob" cx="960" cy="463" r="3"/><circle class="knob" cx="960" cy="499" r="3"/>
      <rect class="drive" x="926" y="320" width="108" height="78" rx="9"/>
      <rect class="drive-face" x="934" y="326" width="92" height="62" rx="5"/>
      <circle class="disk-light" cx="1024" cy="392" r="3"/>
      <path class="cable" id="cable-3" d="M1030 396 C1060 410 1060 470 1048 520"/>
      <g class="dead-mark" data-dead="3"><path d="M940 326 l28 28 -12 8 30 24 M1016 326 l-18 24 10 4 -14 34"/></g>
    </g>
    <rect class="flood" data-flood="1" x="816" y="522" width="318" height="0" fill="url(#water)"/>
  </g>`;

  const toks = `<g class="tokens">${[0, 1, 2, 3].map((p) => tokens(p, keepsakes)).join("")}</g>`;
  const labels = `<g class="labels">
    <text class="tag" id="tag-0" x="186" y="450" text-anchor="middle"></text>
    <text class="tag" id="tag-1" x="284" y="450" text-anchor="middle"></text>
    <text class="tag" id="tag-2" x="561" y="442" text-anchor="middle"></text>
    <text class="tag" id="tag-3" x="980" y="312" text-anchor="middle"></text>
    <g class="fib" id="fib-2" transform="translate(560 300)"><path d="M-46 -26 h92 a8 8 0 0 1 8 8 v16 a8 8 0 0 1 -8 8 h-40 l-8 10 -6 -10 h-38 a8 8 0 0 1 -8 -8 v-16 a8 8 0 0 1 8 -8z"/><text y="-5" text-anchor="middle">"Saved!" (it isn't)</text></g>
  </g>`;
  const hits = `<g class="hits">
    <rect class="hit" data-place="0" x="138" y="296" width="94" height="104" rx="6"/>
    <rect class="hit" data-place="1" x="236" y="296" width="90" height="104" rx="6"/>
    <rect class="hit" data-place="2" x="500" y="324" width="122" height="92" rx="10"/>
    <rect class="hit" data-place="3" x="920" y="314" width="120" height="90" rx="10"/>
  </g>`;
  return `${defs}${sky}${house}${road}${flat}<g class="weather">${snow()}</g>${hits}${toks}${labels}<g class="fx" id="fx"></g>
    <g class="callout" id="callout"><path d="M-122 -58 h244 a6 6 0 0 1 6 6 v34 a6 6 0 0 1 -6 6 h-114 l-8 10 -8 -10 h-114 a6 6 0 0 1 -6 -6 v-34 a6 6 0 0 1 6 -6z"/><text y="-38" text-anchor="middle" class="c1">Not noticed yet</text><text y="-22" text-anchor="middle" class="c2">the archive still counts this copy</text></g>`;
}

export function buildScene(svg, keepsakes) {
  svg.insertAdjacentHTML("beforeend", markup(keepsakes));
  const fx = svg.querySelector("#fx");
  const callout = svg.querySelector("#callout");
  const tokenEls = new Map();
  for (const el of svg.querySelectorAll(".tok")) tokenEls.set(`${el.dataset.n}:${el.dataset.place}`, el);

  function update(report) {
    report.places.forEach((p, i) => {
      for (const el of svg.querySelectorAll(`[data-dead="${i}"]`)) el.classList.toggle("on", p.lost);
      const hit = svg.querySelector(`.hit[data-place="${i}"]`);
      hit.dataset.lost = p.lost;
      hit.dataset.away = !p.attached;
      const group = i <= 1 ? "computer" : i === 2 ? "box" : "drawer";
      const device = svg.querySelector(`[data-place-group="${group}"]`);
      device.classList.toggle("lost", report.places.filter((q) => groupOf(q, report) === group).some((q) => q.lost));
      device.classList.toggle("away", !p.attached && !p.lost);
      const cable = svg.querySelector(`#cable-${i}`);
      if (cable) cable.classList.toggle("loose", !p.attached);
      const fib = svg.querySelector(`#fib-${i}`);
      if (fib) fib.classList.toggle("on", p.lies && !p.lost);
    });
    for (const site of [0, 1]) {
      const flooded = report.places.filter((p) => p.site === site).every((p) => p.lost);
      svg.querySelector(`[data-flood="${site}"]`).classList.toggle("on", flooded);
    }
    for (const k of report.keepsakes) {
      k.copies.forEach((c, place) => {
        const el = tokenEls.get(`${k.n}:${place}`);
        el.dataset.truth = c.truth;
        el.dataset.belief = c.belief;
        el.dataset.approved = c.approved;
        // The archive believes a whole copy is there, and it is not: not noticed yet.
        const believes = c.belief === "verified" || c.belief === "stale";
        el.dataset.unnoticed = believes && c.truth !== "whole" && !report.places[place].lost;
      });
    }
    const unnoticed = svg.querySelector('.tok[data-unnoticed="true"]');
    callout.classList.toggle("on", Boolean(unnoticed));
    if (unnoticed) {
      const { x, y } = tokenAt(Number(unnoticed.dataset.place), Number(unnoticed.dataset.n));
      callout.setAttribute("transform", `translate(${x + 12} ${y - 6})`);
    }
  }

  function groupOf(place, report) {
    const i = report.places.indexOf(place);
    return i <= 1 ? "computer" : i === 2 ? "box" : "drawer";
  }

  /** A copy flies from one place (or the doorstep) to another, with the archive's light. */
  function fly(n, from, to, hue) {
    const start = from === undefined ? DOORSTEP : tokenAt(from, n);
    const end = tokenAt(to, n);
    const g = document.createElementNS(NS, "g");
    g.setAttribute("class", "flight");
    const lift = Math.min(start.y, end.y) - 90;
    const mx = (start.x + end.x) / 2;
    const d = `M${start.x + 12} ${start.y + 12} Q${mx + 12} ${lift} ${end.x + 12} ${end.y + 12}`;
    g.innerHTML = `<path class="trail" d="${d}"/><circle class="spark" r="7" style="fill:${hue}"><animateMotion dur="0.9s" fill="freeze" path="${d}"/></circle>`;
    fx.appendChild(g);
    setTimeout(() => g.remove(), 1400);
  }

  /** The archive's light passes over a copy it is checking. */
  function look(n, place, tone) {
    const { x, y } = tokenAt(place, n);
    const g = document.createElementNS(NS, "g");
    g.setAttribute("class", `look ${tone}`);
    g.setAttribute("transform", `translate(${x + 12} ${y + 12})`);
    g.innerHTML = `<circle r="16"/><path d="M11 11 l9 9"/>`;
    fx.appendChild(g);
    setTimeout(() => g.remove(), tone === "routine" ? 700 : 1600);
  }

  /** A burst over a place: a fault, a fix. */
  function burst(place, tone) {
    const spot = SPOTS[place] ?? { cx: 600, cy: 300 };
    const g = document.createElementNS(NS, "g");
    g.setAttribute("class", `burst ${tone}`);
    g.setAttribute("transform", `translate(${spot.cx} ${spot.cy})`);
    g.innerHTML = `<circle r="10"/><circle r="10" class="late"/>`;
    fx.appendChild(g);
    setTimeout(() => g.remove(), 1200);
  }

  function tag(place, text) {
    const el = svg.querySelector(`#tag-${place}`);
    if (!el || el.textContent === text) return;
    el.textContent = text;
    // A dead computer is told under the middle of its screen, not under one folder.
    if (place === 0) el.setAttribute("x", text.startsWith("dead") ? "235" : "186");
    el.classList.toggle("warn", text.startsWith("dead") || text === "unplugged" || text === "check due");
  }

  return { update, fly, look, burst, tag, tokenAt };
}
