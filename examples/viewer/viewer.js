import {
  interval,
  FrameRenderer,
  MaskEditor,
  axes,
  cameraPresets,
  frameReady,
  orbit,
  projectVoxel,
  projectionSize,
  renderCommand,
  sliceVoxel,
  stepSlice,
  viewGeometry,
  zoomAt,
} from "../../sdk/dist/dicom.js";

const $ = (id) => document.getElementById(id);
const status = (text) => {
  $("status").textContent = text;
};
const worker = new Worker("/examples/viewer/worker.js", { type: "module" });
const requests = new Map();
let serial = 0;
function request(command, bytes) {
  return new Promise((resolve, reject) => {
    const id = ++serial;
    requests.set(id, { resolve, reject });
    worker.postMessage({ id, command, bytes }, bytes ? [bytes.buffer] : []);
  });
}
worker.onmessage = ({ data: { id, out, error } }) => {
  const job = requests.get(id);
  requests.delete(id);
  if (error) job.reject(Error(error));
  else job.resolve(out);
};
worker.onerror = () => {
  for (const job of requests.values()) job.reject(Error("Worker failed"));
  requests.clear();
  status("Worker unavailable. Build the WASM module and reload.");
};
const json = async (cmd) =>
  JSON.parse(new TextDecoder().decode(await request(cmd)));
let source = { request };
const identity = () => ({ pan: [0, 0], zoom: 1 });
let series,
  seriesIndex,
  editor,
  focus,
  camera,
  pendingRuler,
  timer,
  loading = false,
  editing = false;
let tool = "focus",
  marks = [],
  nextId = 1;
function pane(name) {
  const el = $(name),
    canvas = el.querySelector("canvas"),
    svg = el.querySelector("svg");
  const p = {
    el,
    canvas,
    svg,
    image: el.querySelector(".image"),
    viewport: identity(),
  };
  p.painter = new FrameRenderer(
    canvas,
    (message) => {
      if (name === "view")
        $("issue").textContent = message.includes("no_surface")
          ? "No surface in selection"
          : message;
      else status(message);
      p.key = null;
    },
    (ready) => {
      svg.style.visibility = ready ? "visible" : "hidden";
    },
  );
  return p;
}
const slice = pane("slice"),
  view = pane("view");
const sessions = new Map();
const extras = [pane("second"), pane("third")];
let catalogRows = [],
  playback,
  samples = [];
const plane = () => $("plane").value;
const slab = () =>
  $("crop").checked
    ? [Math.max(0, focus[2] - 10), Math.min(series.dims[2] - 1, focus[2] + 10)]
    : [0, series.dims[2] - 1];
function transform(p) {
  const {
    pan: [x, y],
    zoom,
  } = p.viewport;
  p.image.style.transform = `translate(${x}px,${y}px) scale(${zoom})`;
  $(p.el.id + "Zoom").textContent = Math.round(zoom * 100) + "%";
}
function fit(p, aspect) {
  const w = Math.min(p.el.clientWidth, p.el.clientHeight * aspect);
  p.image.style.width = w + "px";
  p.image.style.height = w / aspect + "px";
  transform(p);
}
function draw(p, geometry, opts) {
  const key = renderCommand(
    geometry.plane,
    opts,
    geometry.index,
    geometry.width,
    camera,
  );
  if (p.key === key) return;
  p.cancel?.();
  p.key = key;
  if (p === view) $("issue").textContent = "";
  p.cancel = p.painter.render(source, key, geometry.width, geometry.height);
}
function overlay(p, point, items) {
  const { clientWidth: w, clientHeight: h } = p.image;
  const xy = ([x, y]) => [x * w, y * h];
  const [cx, cy] = xy(point);
  const shape = (tag, attrs, text) => {
    const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [key, value] of Object.entries(attrs))
      node.setAttribute(key, value);
    if (text) node.textContent = text;
    p.svg.append(node);
  };
  p.svg.replaceChildren();
  if (cx >= 0 && cy >= 0) {
    const radius = p === view ? 10 : Math.max(w, h);
    shape("path", {
      d: `M${cx - radius} ${cy}h${radius * 2} M${cx} ${cy - radius}v${radius * 2}`,
      stroke: "#62ece1",
      opacity: 0.7,
      "stroke-width": 1,
    });
  }
  for (const { start, end, label } of items) {
    const [x, y] = xy(start);
    if (end) {
      const [x2, y2] = xy(end);
      shape("line", {
        x1: x,
        y1: y,
        x2,
        y2,
        stroke: "#ffd273",
        "stroke-width": 2,
      });
    }
    shape("circle", { cx: x, cy: y, r: 4, fill: "#ffd273", stroke: "#15191c" });
    shape(
      "text",
      {
        x: x + 7,
        y: y - 6,
        fill: "#ffd273",
        "font-size": 13,
        stroke: "#000",
        "stroke-width": 3,
        "paint-order": "stroke",
      },
      label,
    );
  }
}
function update(preview = false) {
  if (!series) return;
  const g = viewGeometry(series, plane(), focus);
  const [u, v, a] = axes[plane()];
  const [start, end] = slab();
  const opts = {
    series: seriesIndex,
    center: $("wc").valueAsNumber || 0,
    width: Math.max(0.01, $("ww").valueAsNumber || 1),
    invert: $("inverse").checked,
    mask: false,
    segmented: editor.revision > 0,
    revision: editor.revision,
    threshold: +$("threshold").value,
    upper: 1e9,
    start: 0,
    end: series.dims[2] - 1,
    opacity: 1,
    wire: false,
    light: 1,
    stride: 1,
    smooth: 0,
  };
  draw(slice, g, opts);
  fit(slice, (g.width * series.spacing[u]) / (g.height * series.spacing[v]));
  $("index").max = series.dims[a] - 1;
  $("index").value = g.index;
  $("counter").textContent = g.index + 1 + " / " + series.dims[a];
  $("position").textContent = focus.join(" · ");
  $("prev").disabled = g.index === 0;
  $("next").disabled = g.index === series.dims[a] - 1;
  $("level").textContent = opts.threshold;
  $("undo").disabled = !editor.canUndo || editing;
  $("redo").disabled = !editor.canRedo || editing;
  $("mask").disabled = !editor.revision;
  const local = (voxel) => {
    const [x, y] = viewGeometry(series, plane(), voxel).point;
    return [(x + 0.5) / g.width, (y + 0.5) / g.height];
  };
  const items = pendingRuler
    ? marks.concat({ voxel: pendingRuler, label: "…" })
    : marks;
  overlay(
    slice,
    local(focus),
    items
      .filter((m) => m.voxel[a] === g.index && (!m.to || m.to[a] === g.index))
      .map((m) => ({
        label: m.label,
        start: local(m.voxel),
        end: m.to && local(m.to),
      })),
  );
  const otherPlanes = Object.keys(axes).filter((name) => name !== plane());
  for (const [i, p] of extras.entries()) {
    p.el.parentElement.hidden = !series.stack || !$("mpr").checked;
    if (p.el.parentElement.hidden) continue;
    p.plane = otherPlanes[i];
    const geo = viewGeometry(series, p.plane, focus);
    const [x, y] = axes[p.plane];
    $(p.el.id + "Label").textContent = p.plane + " · " + (geo.index + 1);
    draw(p, geo, opts);
    fit(p, (geo.width * series.spacing[x]) / (geo.height * series.spacing[y]));
    overlay(
      p,
      [(geo.point[0] + 0.5) / geo.width, (geo.point[1] + 0.5) / geo.height],
      [],
    );
  }
  if (!series.stack) return;
  const size = projectionSize(512, preview);
  const projection = viewGeometry(series, $("mode").value, focus, size);
  const segmented = $("mask").checked;
  draw(view, projection, {
    ...opts,
    start,
    end,
    segmented,
    revision: segmented ? editor.revision : 0,
  });
  fit(view, 1);
  const project = (voxel) => projectVoxel(series, voxel, camera, 1, start, end);
  overlay(
    view,
    project(focus),
    items
      .map((m) => ({
        label: m.label,
        start: project(m.voxel),
        end: m.to && project(m.to),
      }))
      .filter((m) => m.start && m.end !== null),
  );
  if (preview) {
    clearTimeout(timer);
    timer = setTimeout(() => update(), 160);
  }
}
function reset() {
  slice.viewport = identity();
  view.viewport = identity();
  $("preset").value = "oblique";
  camera = cameraPresets.oblique;
  $("crop").checked = false;
  update();
}
function listMarks() {
  $("marks").replaceChildren();
  for (const mark of marks) {
    const go = document.createElement("button");
    go.textContent =
      mark.label + " · " + mark.voxel.map((n) => n + 1).join("/");
    go.onclick = () => {
      focus = mark.voxel.slice();
      $("plane").value = mark.plane;
      pendingRuler = null;
      update();
    };
    $("marks").append(go);
  }
  $("clear").disabled = !marks.length;
}
async function load(files) {
  if (loading || editing) return;
  stopPlayback();
  samples = [];
  sessions.clear();
  $("seriesList").replaceChildren();
  loading = true;
  source = { request }; // Never reuse a pending frame across studies.
  clearTimeout(timer);
  status("Preparing volume…");
  series = null;
  for (const p of [slice, view, ...extras]) {
    p.cancel?.();
    p.key = null;
    p.canvas.style.visibility = "hidden";
    p.svg.replaceChildren();
  }
  $("issue").textContent = "";
  marks = [];
  pendingRuler = null;
  nextId = 1;
  listMarks();
  try {
    if (files) {
      await request({ op: "clear" });
      for (const file of files)
        await request({ op: "add" }, new Uint8Array(await file.arrayBuffer()));
    }
    const catalog = await json({ op: files ? "catalog" : "demo" });
    catalogRows = catalog.series;
    for (const [i, row] of catalogRows.entries()) {
      const item = new Option(
        i + 1 + " · " + row.modality + " · " + row.dims.join("×"),
        i,
      );
      item.disabled = row.video;
      $("seriesList").add(item);
    }
    const index = catalogRows.findIndex((row) => row.stack);
    chooseSeries(
      index >= 0 ? index : catalogRows.findIndex((row) => !row.video),
    );
    status(files ? "Local only" : "Synthetic CT · Local only");
  } catch (error) {
    status(String(error));
    $("study").textContent = "No stack";
  } finally {
    loading = false;
  }
}
async function edit(operation) {
  if (editing || !series) return;
  editing = true;
  $("seriesList").disabled = true;
  try {
    if (await operation()) status("Mask revision " + editor.revision);
  } catch (e) {
    status(String(e));
  } finally {
    editing = false;
    $("seriesList").disabled = false;
    update();
  }
}
function select(voxel) {
  if (["angle", "cobb", "sample", "roi"].includes(tool)) {
    void measurePoint(voxel);
    return;
  }
  focus = voxel;
  if (tool === "mark") {
    marks.push({ voxel, plane: plane(), label: "M" + nextId++ });
  } else if (tool === "length") {
    if (pendingRuler) {
      const mm = Math.hypot(
        ...voxel.map((n, i) => (n - pendingRuler[i]) * series.spacing[i]),
      );
      marks.push({
        voxel: pendingRuler,
        to: voxel,
        plane: plane(),
        label: mm.toFixed(1) + " mm",
      });
      pendingRuler = null;
    } else pendingRuler = voxel;
  } else if (tool === "brush" || tool === "erase") {
    void edit(() => editor.sphere(voxel, +$("radius").value, tool === "erase"));
  }
  listMarks();
  update();
}
function move(delta) {
  if (!series) return;
  samples = [];
  focus = stepSlice(series.dims, focus, plane(), delta);
  pendingRuler = null;
  update($("crop").checked);
}
for (const p of [slice, view]) {
  let drag;
  p.el.onpointerdown = (e) => {
    if (!series || !e.isPrimary) return;
    const pan = e.shiftKey || e.button !== 0 || tool === "pan";
    if (p === slice && !pan) {
      if (!frameReady(p.canvas, p.key)) return;
      const rect = p.image.getBoundingClientRect();
      const x = ((e.clientX - rect.left) * p.canvas.width) / rect.width;
      const y = ((e.clientY - rect.top) * p.canvas.height) / rect.height;
      if (x >= 0 && y >= 0 && x < p.canvas.width && y < p.canvas.height)
        select(sliceVoxel(series, plane(), +$("index").value, [x, y]));
      return;
    }
    p.el.setPointerCapture(e.pointerId);
    drag = {
      pan,
      x: e.clientX,
      y: e.clientY,
      initial: p.viewport.pan,
      angle: camera,
    };
  };
  p.el.oncontextmenu = (e) => e.preventDefault();
  p.el.onpointermove = (e) => {
    if (!drag || !e.isPrimary || !series) return;
    const dx = e.clientX - drag.x,
      dy = e.clientY - drag.y;
    if (!drag.moved && Math.hypot(dx, dy) < 4) return;
    drag.moved = true;
    if (drag.pan) {
      p.viewport.pan = [drag.initial[0] + dx, drag.initial[1] + dy];
      transform(p);
    } else {
      camera = orbit(drag.angle, dx * 0.55, -dy * 0.55);
      $("preset").value = "custom";
      update(true);
    }
  };
  p.el.onpointerup = async (e) => {
    if (
      !drag ||
      drag.pan ||
      drag.moved ||
      p !== view ||
      !series ||
      !frameReady(p.canvas, p.key) ||
      editing
    )
      return;
    const rect = p.image.getBoundingClientRect();
    const x = ((e.clientX - rect.left) * p.canvas.width) / rect.width;
    const y = ((e.clientY - rect.top) * p.canvas.height) / rect.height;
    if (x < 0 || y < 0 || x >= p.canvas.width || y >= p.canvas.height) return;
    const key = p.key,
      original = source,
      action = tool;
    try {
      const hit = await json({
        ...JSON.parse(key),
        op: "pick",
        points: [[x, y]],
      });
      if (
        source !== original ||
        key !== p.key ||
        tool !== action ||
        !frameReady(p.canvas, key)
      )
        return;
      if (hit) select(hit);
      else status("No voxel at this position");
    } catch (e) {
      status(String(e));
    }
  };
  p.el.onlostpointercapture = () => {
    drag = null;
  };
  p.el.ondblclick = () => {
    if (tool === "pan" || (p === view && tool === "focus")) reset();
  };
  p.el.addEventListener(
    "wheel",
    (e) => {
      if (!series) return;
      e.preventDefault();
      if (p === slice && !e.ctrlKey && !e.metaKey) {
        move(Math.sign(e.deltaY));
        return;
      }
      const rect = p.el.getBoundingClientRect();
      p.viewport = zoomAt(
        p.viewport,
        [
          e.clientX - rect.left - rect.width / 2,
          e.clientY - rect.top - rect.height / 2,
        ],
        Math.exp(-Math.max(-160, Math.min(160, e.deltaY)) * 0.004),
      );
      transform(p);
    },
    { passive: false },
  );
}
$("tools").onclick = (e) => {
  if (e.target.tagName !== "BUTTON") return;
  samples = [];
  tool = e.target.value;
  pendingRuler = null;
  for (const b of $("tools").children)
    b.setAttribute("aria-pressed", b === e.target);
  status(
    {
      focus: "Click a slice to move the crosshair",
      pan: "Drag either view",
      mark: "Click to place a linked mark",
      sample: "Select a voxel",
      roi: "Choose center and radius on one slice",
      angle: "Pick three points on one slice",
      cobb: "Pick two line segments on one slice",
      length: "Choose two points for a 3D distance",
      brush: "Click a slice or 3D surface to paint a sphere",
      erase: "Click a slice or 3D surface to erase a sphere",
    }[tool],
  );
  update();
};
$("clear").onclick = () => {
  marks = [];
  pendingRuler = null;
  listMarks();
  update();
};
$("radius").oninput = (e) => {
  $("mm").textContent = e.target.value + " mm";
};
$("undo").onclick = () => edit(() => editor.undo());
$("redo").onclick = () => edit(() => editor.redo());
$("demo").onclick = () => load();
$("open").onchange = (e) => {
  const files = Array.from(e.target.files);
  e.target.value = "";
  if (files.length) load(files);
};
$("reset").onclick = reset;
$("prev").onclick = () => move(-1);
$("next").onclick = () => move(1);
$("index").oninput = (e) => {
  if (series) move(+e.target.value - focus[axes[plane()][2]]);
};
$("preset").onchange = (e) => {
  camera = cameraPresets[e.target.value];
  update();
};
$("plane").onchange = () => {
  pendingRuler = null;
  update();
};
for (const id of ["mode", "mask", "crop"]) $(id).onchange = () => update();
$("threshold").oninput = () => update(true);
window.onkeydown = (e) => {
  if (!series || tagDialog.open || e.target.matches("select,input")) return;
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "z") {
    e.preventDefault();
    $(e.shiftKey ? "redo" : "undo").click();
  }
  if (["ArrowDown", "ArrowRight"].includes(e.key)) move(1);
  if (["ArrowUp", "ArrowLeft"].includes(e.key)) move(-1);
  if (e.key === "Escape") $("tools").firstElementChild.click();
};
function chooseSeries(index) {
  if (index < 0) throw Error("No supported image series");
  stopPlayback();
  const changed = !!series;
  if (series)
    sessions.set(seriesIndex, {
      editor,
      marks,
      focus,
      plane: plane(),
      mask: $("mask").checked,
      level: $("wc").value,
      width: $("ww").value,
    });
  const saved = sessions.get(index);
  seriesIndex = index;
  series = catalogRows[index];
  $("seriesList").value = String(index);
  editor = saved?.editor ?? new MaskEditor(request, index);
  focus = saved?.focus ?? series.dims.map((n) => Math.floor(n / 2));
  $("study").textContent = series.modality + " · " + series.dims.join(" × ");
  $("wc").value = saved?.level ?? series.window[0];
  $("ww").value = saved?.width ?? series.window[1];
  $("inverse").checked = false;
  $("mask").checked = saved?.mask ?? false;
  $("plane").value = saved?.plane ?? "axial";
  $("mode").value = "volume";
  $("threshold").value = series.modality === "CT" ? 250 : series.window[0];
  for (const id of ["plane", "mpr", "stl"]) $(id).disabled = !series.stack;
  for (const button of document.querySelectorAll(
    '[value="brush"],[value="erase"]',
  ))
    button.disabled = !series.stack;
  if (!series.stack && ["brush", "erase"].includes(tool)) tool = "focus";
  view.el.parentElement.hidden = !series.stack;
  document.querySelector(".grid").classList.toggle("single", !series.stack);
  pendingRuler = null;
  samples = [];
  marks = saved?.marks ?? [];
  listMarks();
  if (changed) status("Series " + (index + 1));
  reset();
}
$("seriesList").onchange = () => chooseSeries(+$("seriesList").value);
function stopPlayback() {
  clearTimeout(playback);
  playback = null;
  $("play").textContent = "Play";
}
$("play").onclick = () => {
  if (!series || playback) return stopPlayback();
  $("play").textContent = "Pause";
  function tick() {
    const a = axes[plane()][2],
      current = focus[a];
    if (frameReady(slice.canvas, slice.key))
      move(current === series.dims[a] - 1 ? -current : 1);
    playback = setTimeout(
      tick,
      Math.max(
        16,
        interval(series, current, 0, series.dims[a] - 1) / +$("rate").value,
      ),
    );
  }
  tick();
};
for (const id of ["wc", "ww", "inverse", "mpr"]) $(id).oninput = () => update();
for (const p of extras) {
  p.el.onclick = (e) => {
    if (!series || !frameReady(p.canvas, p.key)) return;
    const rect = p.image.getBoundingClientRect();
    const x = (e.clientX - rect.left) / rect.width,
      y = (e.clientY - rect.top) / rect.height;
    if (x >= 0 && y >= 0 && x < 1 && y < 1) {
      focus = sliceVoxel(series, p.plane, focus[axes[p.plane][2]], [
        x * p.canvas.width,
        y * p.canvas.height,
      ]);
      update();
    }
  };
}
async function measurePoint(voxel) {
  const current = series,
    selected = plane(),
    action = tool;
  const g = viewGeometry(series, selected, voxel);
  if (
    samples.length &&
    (samples[0].index !== g.index || samples[0].plane !== selected)
  )
    samples = [];
  samples.push(g);
  const count = { sample: 1, angle: 3, cobb: 4, roi: 2 }[action];
  if (samples.length < count) {
    status(samples.length + " / " + count);
    return;
  }
  const points = samples.map((x) => x.point);
  samples = [];
  try {
    let label;
    if (action === "cobb") {
      const [u, v] = axes[selected];
      const angle = (a, b) =>
        Math.atan2(
          (b[1] - a[1]) * series.spacing[v],
          (b[0] - a[0]) * series.spacing[u],
        );
      if ([0, 2].some((i) => points[i].every((n, j) => n === points[i + 1][j])))
        throw Error("Zero length");
      const delta =
        ((Math.abs(angle(points[0], points[1]) - angle(points[2], points[3])) *
          180) /
          Math.PI) %
        180;
      label = "Cobb " + Math.min(delta, 180 - delta).toFixed(1) + "°";
    } else {
      const result = await json({
        op: "measure",
        series: seriesIndex,
        plane: selected,
        index: g.index,
        points,
        mode: action === "roi" ? "circle" : action,
      });
      label =
        action === "roi"
          ? "Mean " +
            result.roi.mean.toFixed(2) +
            " · SD " +
            result.roi.sd.toFixed(2)
          : action === "angle"
            ? result.angle.toFixed(1) + "°"
            : String(result.value);
    }
    if (current !== series) return;
    marks.push({ voxel, plane: selected, label });
    listMarks();
    status(label);
    update();
  } catch (error) {
    status(String(error));
  }
}
function download(blob, name) {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 2000);
}
$("png").onclick = () => {
  if (frameReady(slice.canvas, slice.key))
    slice.canvas.toBlob((blob) => download(blob, "slice.png"));
};
$("stl").onclick = async () => {
  if (!series?.stack) return;
  const [start, end] = slab();
  try {
    const bytes = await request({
      op: "stl",
      series: seriesIndex,
      start,
      end,
      threshold: +$("threshold").value,
      upper: 1e9,
      segmented: $("mask").checked,
    });
    download(new Blob([bytes]), "surface.stl");
  } catch (e) {
    status(String(e));
  }
};
new ResizeObserver(() => update()).observe($("slice"));
load();

const tagDialog = $("tags");
let tagFile,
  tagRows = [];
let tagGeneration = 0;
const tagEdits = new Map();
const tagStatus = (message) => {
  $("tagStatus").textContent = message;
};
$("tagOpen").onclick = () => tagDialog.showModal();

function* flattenTags(rows, prefix = "", parents = []) {
  for (const row of rows) {
    const [group, element] = row.tag.map((n) =>
      n.toString(16).padStart(4, "0"),
    );
    const path = prefix + group + "," + element;
    yield { ...row, path, parents };
    for (const [index, item] of (row.items ?? []).entries())
      yield* flattenTags(item, path + "[" + index + "]/", [
        ...parents,
        [row.tag, index],
      ]);
  }
}

function showTags() {
  const query = $("tagQuery").value.trim().toLowerCase().replace(/[()*]/g, "");
  const matched = tagRows.filter((row) =>
    [
      row.path,
      row.keyword,
      row.vr,
      row.value,
      tagEdits.get(row.path)?.value,
    ].some((value) => value?.toLowerCase().includes(query)),
  );
  const fragment = document.createDocumentFragment();
  for (const row of matched.slice(0, 300)) {
    const label = document.createElement("label");
    label.textContent = row.path + " " + row.vr + " " + (row.keyword ?? "");
    if (row.editable && row.value !== null && row.value.length < 512) {
      const input = document.createElement("input");
      input.value = tagEdits.get(row.path)?.value ?? row.value;
      input.title = "Original: " + row.value;
      input.oninput = () => {
        if (input.value === row.value) tagEdits.delete(row.path);
        else
          tagEdits.set(row.path, {
            tag: row.tag,
            parents: row.parents,
            value: input.value,
          });
        $("tagExport").disabled = !tagEdits.size;
      };
      label.append(input);
    } else {
      const value = document.createElement("span");
      value.textContent = row.value ?? "";
      label.append(value);
    }
    fragment.append(label);
  }
  $("tagRows").replaceChildren(fragment);
  tagStatus(
    matched.length > 300
      ? "Showing the first 300 matches. Refine the search."
      : matched.length + " tags",
  );
}

$("tagQuery").oninput = showTags;
$("tagFile").onchange = async (event) => {
  const generation = ++tagGeneration;
  tagFile = undefined;
  tagRows = [];
  tagEdits.clear();
  $("tagExport").disabled = true;
  showTags();
  const file = event.target.files[0];
  if (!file) return;
  try {
    const data = await request(
      { op: "metadata" },
      new Uint8Array(await file.arrayBuffer()),
    );
    if (generation !== tagGeneration) return;
    tagRows = [...flattenTags(JSON.parse(new TextDecoder().decode(data)))];
    tagFile = file;
    showTags();
  } catch (error) {
    if (generation === tagGeneration) tagStatus(String(error));
  }
};
$("tagExport").onclick = async () => {
  const file = tagFile;
  const edits = [...tagEdits.values()];
  if (!file || !edits.length) return;
  try {
    const data = await request(
      { op: "metadata_export", edits },
      new Uint8Array(await file.arrayBuffer()),
    );
    const url = URL.createObjectURL(
      new Blob([data], { type: "application/dicom" }),
    );
    const link = document.createElement("a");
    link.href = url;
    link.download = "edited.dcm";
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  } catch (error) {
    tagStatus(String(error));
  }
};
