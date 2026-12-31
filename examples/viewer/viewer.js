import {sourceGrid, writeRequest, readResult, maxResultBytes} from "../../sdk/dist/analysis.js";
import {
  interval,
  encodeCanvas,
  setVoxelAxis,
  cachedSlices,
  indexFolder,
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
let serial = 0, workerFailed = false;
function request(command, bytes) {
  return new Promise((resolve, reject) => {
    if (workerFailed) return reject(Error("Worker failed"));
    const id = ++serial;
    requests.set(id, { resolve, reject });
    try {
      worker.postMessage({ id, command, bytes }, bytes ? [bytes.buffer] : []);
    } catch (error) {
      requests.delete(id);
      reject(error);
    }
  });
}
worker.onmessage = ({ data: { id, out, error } }) => {
  const job = requests.get(id);
  if (!job) return;
  requests.delete(id);
  if (error) job.reject(Error(error));
  else job.resolve(out);
};
worker.onerror = worker.onmessageerror = () => {
  workerFailed = true;
  worker.terminate();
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
const components = new Map();
let componentRevision = 0;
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
function clearPane(p) {
  p.cancel?.();
  p.cancel = null;
  p.painter.clear();
  p.key = null;
  p.canvas.style.visibility = "hidden";
  p.svg.replaceChildren();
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
function rangeUpper() {
  return Math.max(+$("threshold").value, Number.isFinite($("upper").valueAsNumber)
    ? $("upper").valueAsNumber : 1e9);
}
function update(preview = false) {
  if (!series) return;
  const g = viewGeometry(series, plane(), focus);
  const [u, v, a] = axes[plane()];
  const [start, end] = slab();
  const component = components.get(seriesIndex);
  const opts = {
    series: seriesIndex,
    center: $("wc").valueAsNumber || 0,
    width: Math.max(0.01, $("ww").valueAsNumber || 1),
    invert: $("inverse").checked,
    mask: false,
    segmented: editor.revision > 0 || (!!component && $("mask").checked),
    revision: component ?? editor.revision,
    threshold: +$("threshold").value,
    upper: rangeUpper(),
    start: 0,
    end: series.dims[2] - 1,
    opacity: $("tissue").value === "soft" ? 0.36 : 1,
    mipRange: $("upper").value !== "",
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
  focus.forEach((value,i) => {
    const input = $("axis"+i);
    input.max = series.dims[i]-1;
    if (input !== document.activeElement) input.value = value;
  });
  $("prev").disabled = g.index === 0;
  $("next").disabled = g.index === series.dims[a] - 1;
  $("level").textContent = opts.threshold;
  $("upper").min = opts.threshold;
  $("undo").disabled = !editor.canUndo || editing;
  $("redo").disabled = !editor.canRedo || editing;
  $("mask").disabled = !editor.revision && !component;
  $("isolate").disabled = $("exclude").disabled = editing || !series.stack || series.color || editor.revision > 0;
  $("restore").disabled = editing || !component;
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
    if (p.el.parentElement.hidden) {
      if (p.key) clearPane(p);
      continue;
    }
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
    revision: segmented ? (component ?? editor.revision) : 0,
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
let originals = [], exporting = false;
$("bundleOpen").onclick = () => {
  if (!series || loading || editing || exporting) return;
  stopPlayback();
  update();
  $("exportStatus").textContent = "";
  $("rawInfo").textContent = "Axial slice " + (focus[2]+1) + " · " +
    series.dims.slice(0,2).join("×") + (series.color ? " · RGB8" : " · Float32 LE · " + series.unit);
  $("pgm").disabled = $("pixels").disabled = series.color;
  $("ohai").hidden = true;
  try {
    const grid = sourceGrid(series);
    $("aiStart").max = $("aiEnd").max = grid.dims[2];
    $("aiStart").value = $("aiEnd").value = focus[2] + 1;
    $("aiImport").disabled = !!editor.revision || components.has(seriesIndex);
    $("ohai").hidden = !globalThis.crypto?.subtle;
  } catch { /* Only portable axial CT stacks have an OHAI source grid. */ }
  $("bundle").showModal();
};
async function downloadStudy(kind) {
  if (exporting || loading || editing || !series) return;
  exporting = true;
  $("batch").disabled = $("seriesList").disabled = true;
  let zipOpen = false;
  const report = $("exportStatus");
  report.textContent = "Preparing…";
  try {
    let data;
    let filename = "axial-slice." + kind;
    if (kind === "png" || kind === "webp") {
      const pane = series.stack && $("exportPane").value === "view" ? view : slice;
      filename = pane.el.id + "." + kind;
      data = await encodeCanvas(pane.canvas, pane.key, kind);
    } else if (kind === "ohai") {
      const selected = seriesIndex;
      const plan = {...sourceGrid(series), kind:$("aiTask").value,
        start:$("aiStart").valueAsNumber-1, end:$("aiEnd").valueAsNumber-1, position:[...focus]};
      filename = "openhealth-request.ohai";
      data = await writeRequest(plan, index =>
        request({op:"hu",series:selected,index}), {
        progress: count => {report.textContent = "Preparing slice " + count;}
      });
    } else if (kind === "raw") {
      const [w,h] = series.dims;
      const index = Math.round(focus[2]);
      filename = "axial-" + (index+1) + "-" + w + "x" + h + (series.color ? "-rgb8.raw" : "-f32le.raw");
      data = await request({ op: "export_raw", series: seriesIndex, index });
      if (data.length !== w*h*(series.color ? 3 : 4)) throw Error("Unexpected RAW size");
    } else if (kind === "zip") {
      filename = "dicom-studies.zip";
      await request({ op: "export_begin" });
      zipOpen = true;
      for (const file of originals)
        await request({ op: "export_add" }, new Uint8Array(await file.arrayBuffer()));
      data = await request({ op: "export_finish" });
      zipOpen = false;
    } else {
      data = await request({ op: kind === "pgm" ? "export_pgm" : "export_pixels",
        series: seriesIndex, index: Math.round(focus[2]) });
    }
    download(data instanceof Blob ? data : new Blob([data]), filename);
    report.textContent = "Download requested";
  } catch (e) {
    report.textContent = String(e);
    if (zipOpen && !workerFailed) await request({ op: "export_cancel" }).catch(() => {});
  } finally {
    exporting = false;
    $("batch").disabled = $("seriesList").disabled = false;
  }
}
$("aiExport").onclick = () => downloadStudy("ohai");
$("aiImport").onclick = () => $("aiFile").click();
$("aiFile").onchange = async event => {
  const file=event.target.files[0];
  event.target.value="";
  if (!file || !series || exporting || loading || editing || editor.revision || components.has(seriesIndex)) return;
  const report=$("exportStatus");
  await edit(async () => {
    try {
      if (file.size>maxResultBytes) throw Error("Result exceeds size limit");
      const result=await readResult(new Uint8Array(await file.arrayBuffer()),sourceGrid(series));
      const {kind,start,end}=result.plan;
      if (!result.count) throw Error("Result has an empty mask");
      await request({op:"segment",series:seriesIndex},result.mask);
      components.set(seriesIndex,--componentRevision);
      $("mask").checked=true;
      $("aiImport").disabled=true;
      if (result.focus) focus=result.focus;
      $("bundle").close();
      status("AI mask for review · "+kind+" · slices "+(start+1)+"–"+(end+1)+" · Restore to remove");
    } catch (error) {
      report.textContent=String(error);
      status("AI result not applied");
    }
    return false;
  });
};
$("savePng").onclick = () => downloadStudy("png");
$("saveWebp").onclick = () => downloadStudy("webp");
$("saveRaw").onclick = () => downloadStudy("raw");
$("originals").onclick = () => downloadStudy("zip");
$("pgm").onclick = () => downloadStudy("pgm");
$("pixels").onclick = () => downloadStudy("txt");
let scanning, indexedGroups = [];
$("batch").onchange = () => {
  const group = indexedGroups[$("batch").selectedIndex];
  if (group) load(group.files, true);
};
$("chooseFolder").onclick = () => $("folder").click();
$("stopScan").onclick = () => $("folderDialog").close();
$("folderDialog").onclose = () => {
  scanning?.abort();
  scanning = null;
  $("loadGroup").onclick = null;
};
$("folder").onchange = async (event) => {
  const files = Array.from(event.target.files);
  event.target.value = "";
  if (!files.length || loading || editing || exporting || scanning) return;
  stopPlayback();
  const controller = scanning = new AbortController();
  const dialog = $("folderDialog"), list = $("folderSeries"), open = $("loadGroup");
  const progress = $("scanProgress");
  list.replaceChildren();
  list.hidden = open.disabled = true;
  dialog.showModal();
  try {
    const { groups, skipped } = await indexFolder(files,
      async bytes => JSON.parse(new TextDecoder().decode(await request({op:"folder_info"}, bytes))),
      i => { progress.textContent = "Checking " + (i+1) + " / " + files.length; },
      controller.signal);
    if (!dialog.open || controller.signal.aborted) return;
    progress.textContent = groups.length + " series / batches · " + skipped + " skipped";
    if (!groups.length) return;
    const choose = () => {
      const files = groups[list.selectedIndex]?.files;
      if (!files) return;
      indexedGroups = groups;
      $("batch").replaceChildren();
      for (const option of list.options) $("batch").add(new Option(option.text,option.value));
      $("batch").selectedIndex = list.selectedIndex;
      $("batchLabel").hidden = groups.length < 2;
      dialog.close();
      load(files,true);
    };
    for (const [i, group] of groups.entries())
      list.add(new Option((i+1) + " · " + group.label + " · " + group.frames + " frames", i));
    list.selectedIndex = 0;
    list.hidden = open.disabled = false;
    open.onclick = choose;
    if (groups.length === 1) choose();
  } catch (e) {
    if (!controller.signal.aborted) progress.textContent = String(e);
  }
};
async function load(files, fromFolder = false) {
  if (loading || editing || exporting) return;
  if (!fromFolder) {
    indexedGroups = [];
    $("batchLabel").hidden = true;
    $("batch").replaceChildren();
  }
  $("batch").disabled = true;
  originals = [];
  catalogRows = [];
  $("originals").disabled = true;
  $("bundleOpen").disabled = true;
  stopPlayback();
  samples = [];
  sessions.clear();
  components.clear();
  $("seriesList").replaceChildren();
  loading = true;
  source = cachedSlices({ request }); // Never reuse a pending frame across studies.
  clearTimeout(timer);
  status("Preparing volume…");
  series = null;
  for (const p of [slice, view, ...extras]) clearPane(p);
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
    originals = files || [];
    $("originals").disabled = !originals.length;
    $("bundleOpen").disabled = false;
    status(files ? "Local only · " + catalog.skipped + " skipped · " + catalog.duplicates + " duplicates" : "Synthetic CT · Local only");
  } catch (error) {
    status(String(error));
    $("study").textContent = "No stack";
  } finally {
    loading = false;
    $("batch").disabled = false;
  }
}
async function edit(operation) {
  if (editing || exporting || !series) return;
  editing = true;
  $("batch").disabled = true;
  $("seriesList").disabled = true;
  try {
    if (await operation()) status("Mask revision " + editor.revision);
  } catch (e) {
    status(String(e));
  } finally {
    editing = false;
    $("batch").disabled = false;
    $("seriesList").disabled = false;
    update();
  }
}
async function componentAction(action) {
  if (!series?.stack || editing || loading || editor.revision || series.color) return;
  stopPlayback();
  await edit(async () => {
    status("Computing connected voxels…");
    if (action === "restore") {
      if (!components.has(seriesIndex)) return false;
      await request({op:"clear_segment", series:seriesIndex});
      components.delete(seriesIndex);
      $("mask").checked = false;
    } else {
      await request({op:"connected_mask", series:seriesIndex, dims:series.dims,
        voxel:focus, threshold:+$("threshold").value, upper:rangeUpper(), remove:action==="exclude"});
      components.set(seriesIndex, --componentRevision);
      $("mask").checked = true;
    }
    status(action === "restore" ? "Original volume" : "Connected intensity mask · Not anatomical segmentation");
    return false;
  });
}
for (const action of ["isolate","exclude","restore"]) $(action).onclick = () => componentAction(action);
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
    if (components.has(seriesIndex)) return status("Restore the connected mask before painting");
    void edit(() => editor.sphere(voxel, +$("radius").value, tool === "erase"));
  }
  listMarks();
  update();
}
function move(delta) {
  if (!series) return;
  samples = [];
  const next = stepSlice(series.dims, focus, plane(), delta);
  if (next.every((v,i) => v === focus[i])) return;
  focus = next;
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
        move(Math.sign(e.deltaY) * +$("step").value);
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
$("prev").onclick = () => move(-$("step").value);
$("next").onclick = () => move(+$("step").value);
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
for (let axis=0; axis<3; axis++) {
  $("axis"+axis).onchange = e => {
    if (!series) return;
    stopPlayback();
    if (Number.isSafeInteger(e.target.valueAsNumber))
      focus = setVoxelAxis(series.dims,focus,axis,e.target.valueAsNumber);
    e.target.value = focus[axis];
    samples = [];
    pendingRuler = null;
    update();
  };
}
const presets = {
  bone: ["mesh", 300, 3000, 500, 1800],
  vessel: ["mip", 70, 550, 300, 550],
  soft: ["volume", -90, 160, 40, 350],
  exclude: ["volume", -100, 250, 60, 400],
};
$("tissue").onchange = () => {
  const preset=presets[$("tissue").value];
  if (preset) {
    [$("mode").value,$("threshold").value,$("upper").value,$("wc").value,$("ww").value]=preset;
    $("mask").checked=false;
    status("CT intensity filter only · Overlapping tissues may be included or hidden");
  } else $("upper").value="";
  update();
};
for (const id of ["threshold","upper"]) $(id).oninput = () => {
  $("tissue").value="custom";
  if (id==="threshold" && $("upper").value!=="" && +$("upper").value < +$("threshold").value)
    $("upper").value=$("threshold").value;
  update(true);
};
$("upper").onchange = () => {
  if ($("upper").value!=="") $("upper").value=rangeUpper();
  update();
};
window.onkeydown = (e) => {
  if (!series || document.querySelector("dialog[open]") || e.target.matches("select,input")) return;
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "z") {
    e.preventDefault();
    $(e.shiftKey ? "redo" : "undo").click();
  }
  const n = +$("step").value;
  const jump = { ArrowDown:n, ArrowRight:n, ArrowUp:-n, ArrowLeft:-n,
    PageDown:10, PageUp:-10, Home:-series.dims[axes[plane()][2]], End:series.dims[axes[plane()][2]] };
  if (Object.hasOwn(jump, e.key)) {
    e.preventDefault();
    stopPlayback();
    move(jump[e.key]);
  }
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
  $("tissue").disabled = series.modality !== "CT" || series.unit !== "HU";
  $("tissue").value = "custom";
  $("upper").value = "";
  $("threshold").value = series.modality === "CT" ? 250 : series.window[0];
  for (const id of ["plane", "mpr", "stl"]) $(id).disabled = !series.stack;
  for (const button of document.querySelectorAll(
    '[value="brush"],[value="erase"]',
  ))
    button.disabled = !series.stack;
  if (!series.stack && ["brush", "erase"].includes(tool)) {
    tool = "focus";
    for (const button of $("tools").children)
      button.setAttribute("aria-pressed", button.value === tool);
  }
  $("exportPane").disabled = !series.stack;
  if (!series.stack) {
    for (const p of [view, ...extras]) clearPane(p);
    $("exportPane").value = "slice";
  }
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
  if (!series || playback || series.dims[axes[plane()][2]] < 2) return stopPlayback();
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
  $("exportPane").value = "slice";
  $("bundleOpen").click();
  downloadStudy("png");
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
      upper: rangeUpper(),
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
  $("embeddedPdf").hidden = true;
  showTags();
  const file = event.target.files[0];
  if (!file) return;
  try {
    let data, partial = false;
    try {
      data = await request({ op: "metadata" }, new Uint8Array(await file.arrayBuffer()));
    } catch {
      partial = true;
      data = await request({ op: "header" }, new Uint8Array(await file.arrayBuffer()));
    }
    if (generation !== tagGeneration) return;
    tagRows = [...flattenTags(JSON.parse(new TextDecoder().decode(data)))];
    if (partial) {
      for (const row of tagRows) row.editable = false;
    } else {
      tagFile = file;
      $("embeddedPdf").hidden = !tagRows.some(row =>
        row.path === "0042,0012" && row.value?.trim().toLowerCase() === "application/pdf");
    }
    showTags();
    if (partial) tagStatus("Partial header · read only");
  } catch (error) {
    if (generation === tagGeneration) tagStatus(String(error));
  }
};
$("embeddedPdf").onclick = async () => {
  const file = tagFile;
  if (!file) return;
  try {
    const data = await request({ op: "document_pdf" }, new Uint8Array(await file.arrayBuffer()));
    if (file !== tagFile) return;
    const link = document.createElement("a");
    const url = URL.createObjectURL(new Blob([data], { type: "application/pdf" }));
    link.href = url;
    link.download = "document.pdf";
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 30000);
  } catch (error) {
    tagStatus(String(error));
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
