const state = { data: null, tab: "instellingen" };

const $ = (id) => document.getElementById(id);

function showMessage(text, isError) {
  const el = $("message");
  el.hidden = !text;
  el.textContent = text || "";
  el.classList.toggle("error", Boolean(isError));
}

async function api(path, options) {
  const response = await fetch(path, {
    headers: { "Content-Type": "application/json" },
    ...options,
  });
  const body = await response.json().catch(() => ({}));
  if (!response.ok) {
    throw new Error(body.error || response.statusText);
  }
  return body;
}

function raceId() {
  return state.data && state.data.race ? state.data.race.id : null;
}

function eventId() {
  return state.data && state.data.event ? state.data.event.id : null;
}

async function refresh() {
  state.data = await api("/api/state");
  render();
}

async function run(fn) {
  try {
    showMessage("");
    const result = await fn();
    if (result && result.state) state.data = result.state;
    else if (result && result.loaded !== undefined) state.data = result;
    else await refresh();
    render();
  } catch (err) {
    showMessage(err.message, true);
  }
}

function render() {
  const data = state.data || { loaded: false, events: [] };
  const select = $("eventSelect");
  const current = eventId();
  select.innerHTML = (data.events || [])
    .map((event) => `<option value="${event.id}" ${event.id === current ? "selected" : ""}>${escapeHtml(event.name)}</option>`)
    .join("");

  $("activeRace").textContent = data.loaded
    ? `${data.event.name} — ${data.race.name} (${data.phase})`
    : "Geen wedstrijd geladen";
  const counters = data.counters || { kop: 0, peloton: 0, totaal: 0, ronden_te_gaan: 0 };
  $("kop").textContent = counters.kop;
  $("peloton").textContent = counters.peloton;
  $("totaal").textContent = counters.totaal;
  $("tegaan").textContent = counters.ronden_te_gaan;
  $("clock").textContent = data.clock || "0.000";
  $("phaseLabel").textContent = data.loaded ? `Fase: ${data.phase}` : "Niet geladen";
  $("syncLabel").textContent = data.event && data.event.synced_at
    ? `Gesynchroniseerd ${data.event.synced_at}`
    : data.loaded ? "Nog niet gesynchroniseerd" : "";

  if (data.race) {
    $("startAtFinish").checked = data.race.start_at_finish;
    $("plannedLaps").value = data.race.planned_laps;
    $("raceName").value = data.race.name;
    $("autoFinish").checked = data.race.auto_finish;
    $("lapsBehind").value = data.race.auto_finish_laps_behind;
    $("maxInterval").value = data.race.auto_finish_max_interval_secs;
  }

  const passings = data.passings || [];
  $("passCount").textContent = passings.length;
  $("passTable").innerHTML = passings.map((p) => `<tr>
    <td>${escapeHtml(p.transponder)}</td><td>${escapeHtml(p.tijd)}</td><td>${p.hits}</td>
    <td>${p.strength}</td><td>${escapeHtml(p.decoder)}</td><td>${escapeHtml(p.source)}</td>
    <td>${p.counted ? "ja" : escapeHtml(p.reden || "nee")}</td></tr>`).join("");

  $("unknownTable").innerHTML = (data.unknown_transponders || []).map((p) => `<tr>
    <td>${escapeHtml(p.transponder)}</td><td>${escapeHtml(p.passed_at)}</td>
    <td>${p.hits}</td><td>${p.strength}</td></tr>`).join("");

  const raceRiders = data.race_riders || [];
  const riders = data.riders || [];
  $("riderTable").innerHTML = riders.map((rider) => {
    const live = raceRiders.find((r) => r.id === rider.id) || {};
    return `<tr>
      <td>${escapeHtml(rider.relnr)}</td><td>${escapeHtml(rider.bib)}</td><td>${escapeHtml(rider.name)}</td>
      <td>${live.laps ?? 0}</td><td>${escapeHtml(rider.transponder || "")}</td>
      <td>${rider.signed_on ? "ja" : "nee"}</td><td>${rider.competition ? "ja" : "nee"}</td>
      <td>${escapeHtml(live.status || "")}</td>
      <td><button type="button" data-delete="${rider.id}">Verwijder</button></td></tr>`;
  }).join("");

  $("riderPick").innerHTML = riders.map((rider) =>
    `<option value="${rider.id}">${escapeHtml(rider.bib)} ${escapeHtml(rider.name)}</option>`
  ).join("");

  $("eventLog").innerHTML = (data.race_events || []).map((ev) => `<tr>
    <td>${escapeHtml(ev.at)}</td><td>${escapeHtml(ev.event_type)}</td>
    <td>${ev.session_nr}</td><td>${ev.group_nr}</td><td>${escapeHtml(ev.note)}</td></tr>`).join("");

  $("lapTable").innerHTML = passings.map((p) => `<tr>
    <td>${escapeHtml(p.tijd)}</td><td>${p.lap ?? ""}</td><td>${escapeHtml(p.bib || "")}</td>
    <td>${escapeHtml(p.naam || "")}</td><td>${p.ronde ?? ""}</td>
    <td>${p.counted ? "" : escapeHtml(p.reden || "")}</td></tr>`).join("");

  $("standTable").innerHTML = (data.stand || []).map((row) => `<tr>
    <td>${row.nr}</td><td>${escapeHtml(row.bib)}</td><td>${escapeHtml(row.name)}</td>
    <td>${row.laps}</td><td>${escapeHtml(row.time)}</td><td>${escapeHtml(row.group)}</td>
    <td>${escapeHtml(row.status)}</td><td>${escapeHtml(row.voor)}</td>
    <td>${escapeHtml(row.kop)}</td><td>${escapeHtml(row.interval)}</td></tr>`).join("");

  const riderById = Object.fromEntries(riders.map((r) => [r.id, r]));
  $("resultTable").innerHTML = (data.results || []).map((row) => {
    const rider = riderById[row.rider_id] || {};
    return `<tr>
      <td>${row.rank ?? ""}</td><td>${escapeHtml(rider.relnr || "")}</td>
      <td>${escapeHtml(rider.bib || "")}</td><td>${escapeHtml(rider.name || "")}</td>
      <td>${row.laps}</td><td>${escapeHtml(formatMs(row.time_ms))}</td><td>${escapeHtml(row.status)}</td>
      <td>${escapeHtml(row.kop)}</td><td>${escapeHtml(row.interval)}</td></tr>`;
  }).join("");
}

function formatMs(value) {
  if (value === null || value === undefined || value === "") return "";
  const ms = Math.max(0, Number(value));
  const minutes = Math.floor(ms / 60000);
  const seconds = Math.floor((ms % 60000) / 1000);
  const millis = String(ms % 1000).padStart(3, "0");
  if (minutes > 0) return `${minutes}:${String(seconds).padStart(2, "0")}.${millis}`;
  return `${seconds}.${millis}`;
}

function escapeHtml(value) {
  return String(value ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

document.querySelectorAll(".tab").forEach((button) => {
  button.addEventListener("click", () => {
    state.tab = button.dataset.tab;
    document.querySelectorAll(".tab").forEach((b) => b.classList.toggle("active", b === button));
    document.querySelectorAll(".panel").forEach((panel) => {
      panel.hidden = panel.id !== `tab-${state.tab}`;
    });
    if (state.tab === "archief") refreshArchive();
  });
});

$("btnLoad").onclick = () => run(async () => {
  const id = $("eventSelect").value;
  if (!id) throw new Error("Kies een evenement");
  return api(`/api/events/${id}/load`, { method: "POST", body: "{}" });
});

$("btnCreateEvent").onclick = () => run(async () => api("/api/events", {
  method: "POST",
  body: JSON.stringify({
    name: $("eventName").value,
    venue: $("eventVenue").value,
    event_date: $("eventDate").value || null,
    planned_laps: Number($("newPlannedLaps").value || 3),
  }),
}));

$("btnAddRider").onclick = () => run(async () => {
  if (!eventId()) throw new Error("Maak of laad eerst een evenement");
  return api(`/api/events/${eventId()}/riders`, {
    method: "POST",
    body: JSON.stringify({
      relnr: $("relnr").value,
      bib: $("bib").value,
      name: $("riderName").value,
      club: $("club").value,
      transponder: $("transponder").value,
      signed_on: $("signedOn").checked,
      competition: $("competition").checked,
    }),
  });
});

$("btnPullRider").onclick = () => run(async () => {
  if (!eventId()) throw new Error("Maak of laad eerst een evenement");
  return api(`/api/events/${eventId()}/riders/from-central`, {
    method: "POST",
    body: JSON.stringify({
      relnr: $("pullRelnr").value,
      bib: $("pullBib").value,
      transponder: $("pullChip").value,
    }),
  });
});

$("riderTable").addEventListener("click", (event) => {
  const id = event.target.dataset.delete;
  if (!id) return;
  run(async () => api(`/api/riders/${id}`, { method: "DELETE" }));
});

$("btnSaveTrack").onclick = () => run(async () => {
  if (!raceId()) throw new Error("Laad eerst een evenement");
  return api(`/api/races/${raceId()}/settings`, {
    method: "POST",
    body: JSON.stringify({
      start_at_finish: $("startAtFinish").checked,
      planned_laps: Number($("plannedLaps").value),
      name: $("raceName").value,
    }),
  });
});

$("btnSaveFinish").onclick = () => run(async () => {
  if (!raceId()) throw new Error("Laad eerst een evenement");
  return api(`/api/races/${raceId()}/settings`, {
    method: "POST",
    body: JSON.stringify({
      auto_finish: $("autoFinish").checked,
      auto_finish_laps_behind: Number($("lapsBehind").value),
      auto_finish_max_interval_secs: Number($("maxInterval").value),
    }),
  });
});

function raceAction(path) {
  return () => run(async () => {
    if (!raceId()) throw new Error("Laad eerst een evenement");
    return api(`/api/races/${raceId()}/${path}`, { method: "POST", body: "{}" });
  });
}

$("btnBegin").onclick = raceAction("begin");
$("btnStart").onclick = raceAction("start");
$("btnPause").onclick = raceAction("pause");
$("btnFinish").onclick = raceAction("finish");
$("btnEnd").onclick = raceAction("end");
$("btnPremieBel").onclick = raceAction("premiebel");
$("btnPremie").onclick = () => run(async () => {
  if (!raceId()) throw new Error("Laad eerst een evenement");
  return api(`/api/races/${raceId()}/premie`, { method: "POST", body: JSON.stringify({ aantal: 3 }) });
});

$("btnFinishRider").onclick = () => run(async () => {
  if (!raceId()) throw new Error("Laad eerst een evenement");
  return api(`/api/races/${raceId()}/finish-rider`, {
    method: "POST",
    body: JSON.stringify({ rider_id: $("riderPick").value }),
  });
});

$("btnMissed").onclick = () => run(async () => {
  if (!raceId()) throw new Error("Laad eerst een evenement");
  return api(`/api/races/${raceId()}/missed`, {
    method: "POST",
    body: JSON.stringify({ rider_id: $("riderPick").value }),
  });
});

$("btnSimPass").onclick = () => run(async () => {
  if (!raceId()) throw new Error("Laad eerst een evenement");
  return api(`/api/races/${raceId()}/passings`, {
    method: "POST",
    body: JSON.stringify({ transponder: $("simChip").value, hits: 8, strength: 70, decoder: "finish" }),
  });
});

$("btnSimLap").onclick = () => run(async () => {
  if (!raceId()) throw new Error("Laad eerst een evenement");
  return api(`/api/races/${raceId()}/simulate-lap`, { method: "POST", body: "{}" });
});

$("btnDecoder").onclick = () => run(async () => {
  await api("/api/decoder/connect", {
    method: "POST",
    body: JSON.stringify({ host: $("decoderHost").value, port: Number($("decoderPort").value) }),
  });
});

$("btnLogfile").onclick = () => run(async () => {
  if (!raceId()) throw new Error("Laad eerst een evenement");
  const file = $("logfile").files[0];
  if (!file) throw new Error("Kies een logfile");
  const log = JSON.parse(await file.text());
  return api(`/api/races/${raceId()}/replay`, { method: "POST", body: JSON.stringify(log) });
});

$("btnUitslag").onclick = () => {
  document.querySelector('[data-tab="wedstrijd"]').click();
  $("resultTable").scrollIntoView({ behavior: "smooth" });
};

$("btnSync").onclick = () => run(async () => {
  if (!eventId()) throw new Error("Laad eerst een evenement");
  const result = await api(`/api/events/${eventId()}/sync`, { method: "POST", body: "{}" });
  showMessage(`Archief bijgewerkt: ${result.sync.riders} rijders, ${result.sync.results} uitslagen`);
  return result;
});

async function refreshArchive() {
  try {
    const riders = await api("/api/central/riders");
    const results = await api("/api/central/results");
    $("centralRiders").innerHTML = (riders.riders || []).map((r) =>
      `<tr><td>${escapeHtml(r.relnr)}</td><td>${escapeHtml(r.name)}</td><td>${escapeHtml(r.club)}</td></tr>`
    ).join("");
    $("centralResults").innerHTML = (results.results || []).map((r) =>
      `<tr><td>${escapeHtml(r.event_name)}</td><td>${escapeHtml(r.race_name)}</td><td>${r.rank ?? ""}</td>
       <td>${escapeHtml(r.relnr)}</td><td>${escapeHtml(r.rider_name)}</td><td>${r.laps}</td>
       <td>${escapeHtml(r.status)}</td></tr>`
    ).join("");
  } catch (err) {
    showMessage(err.message, true);
  }
}

$("btnRefreshArchive").onclick = refreshArchive;

refresh().catch((err) => showMessage(err.message, true));
setInterval(() => {
  if (state.data && (state.data.phase === "started" || state.data.phase === "paused")) {
    refresh().catch(() => {});
  }
}, 1000);
