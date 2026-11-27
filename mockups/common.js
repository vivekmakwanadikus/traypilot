// Shared mockup behavior: fake data, page nav, theme, component state, logs, settings.
// Each mockup supplies markup + CSS only; hooks are data-* attributes.
const COMPONENTS = [
  { name: "MySQL", kind: "db", port: 3306, detail: "mysql-8.0.30" },
  { name: "MariaDB", kind: "db", port: 3307, detail: "mariadb-10.6.20" },
  { name: "Sophos login", kind: "portal", port: null, detail: "192.168.1.1:8090" },
  { name: "PowerShell helper", kind: "helper", port: null, detail: "db.ps1" },
];
const state = [
  { on: true, pid: 11842, text: "Since 09:13" },
  { on: false, pid: null, text: "Port 3307 in use by an unmanaged process" },
  { on: true, pid: null, text: "Since 09:14" },
  { on: false, pid: null, text: "Not started this session" },
];

const LOGS = [
  ["09:14:02", "Sophos", "Logged in to https://192.168.1.1:8090"],
  ["09:13:58", "MySQL", "Started mysqld.exe on port 3306, PID 11842"],
  ["09:13:58", "MariaDB", "Port 3307 already has a listener; not adopting it"],
  ["09:13:47", "App", "Sign-in launch; starting enabled components after 15 s"],
  ["09:13:47", "Updates", "TrayPilot 0.1.2 is current"],
  ["Yesterday 18:31", "App", "Quit gracefully; stopped MySQL and helper"],
  ["Yesterday 18:31", "MySQL", "Shutdown via mysqladmin as root"],
  ["Yesterday 12:02", "Helper", "PowerShell helper started, PID 9930"],
];

const SETTINGS = [
  ["Startup", [
    ["check", "Start app at Windows sign-in", true],
    ["field", "Sign-in delay (seconds)", "15", "narrow"],
    ["check", "Run MySQL at sign-in", true],
    ["check", "Run MariaDB at sign-in", true],
    ["check", "Run Sophos login at sign-in", true],
    ["check", "Run PowerShell helper at sign-in", true],
  ]],
  ...["MySQL", "MariaDB"].map((db, i) => {
    const base = "C:\\laragon\\bin\\mysql\\" +(i ? "mariadb-10.6.20-winx64" : "mysql-8.0.30-winx64");
    return [db, [
      ["field", "Server executable", base + String.raw`\bin\mysqld.exe`],
      ["field", "Defaults file (my.ini)", base + String.raw`\my.ini`],
      ["field", "Admin executable (mysqladmin.exe)", base + String.raw`\bin\mysqladmin.exe`],
      ["field", "Port", i ? "3307" : "3306", "narrow"],
      ["field", "Shutdown admin user", "root", "narrow"],
      ["field", "Shutdown password environment variable", i ? "MARIADB_ADMIN_PASS" : "MYSQL_ADMIN_PASS"],
    ]];
  }),
  ["Sophos", [
    ["field", "Portal URL", "https://192.168.1.1:8090"],
    ["note", "Uses PORTAL_USER and PORTAL_PASS from your Windows environment. Restart the app after changing them."],
    ["check", "Allow self-signed portal certificates", true],
  ]],
  ["PowerShell helper", [
    ["field", "PowerShell 7 executable", String.raw`C:\Users\you\AppData\Local\Microsoft\WindowsApps\pwsh.exe`],
  ]],
  ["Updates", [
    ["field", "GitHub repository (owner/repository)", "owner/tray-pilot"],
    ["check", "Check, install and restart for updates automatically", true],
    ["note", "Updates keep running components. Checks run 30 s after launch, then every 6 hours."],
  ]],
];

const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
let page = "dashboard", previous = "dashboard";

function go(p) {
  if (!$(`[data-page="${p}"]`)) return; // mockups without that page (05 has no write page)
  if (p === "write" && page !== "write") previous = page;
  page = p;
  $$("[data-page]").forEach((el) => (el.hidden = el.dataset.page !== p));
  $$("[data-nav]").forEach((el) => el.setAttribute("aria-current", el.dataset.nav === p ? "page" : "false"));
  document.documentElement.dataset.current = p;
}

function render() {
  state.forEach((s, i) => {
    $$(`[data-comp="${i}"]`).forEach((el) => el.classList.toggle("on", s.on));
    $$(`[data-status="${i}"]`).forEach((el) => (el.textContent = s.text));
    $$(`[data-pid="${i}"]`).forEach((el) => (el.textContent = s.pid ?? "—"));
    $$(`[data-state="${i}"]`).forEach((el) => (el.textContent = s.on ? (i === 2 ? "Logged in" : "Running") : "Stopped"));
    $$(`[data-switch="${i}"]`).forEach((el) => el.setAttribute("aria-checked", s.on));
    $$(`[data-stop="${i}"]`).forEach((el) => (el.disabled = !s.on));
    if (i !== 2) $$(`[data-start="${i}"]`).forEach((el) => (el.disabled = s.on));
  });
  const n = state.filter((s) => s.on).length;
  $$("[data-count]").forEach((el) => (el.textContent = n));
  $$("[data-total]").forEach((el) => (el.textContent = state.length));
}

function start(i) {
  const pid = i === 2 ? null : 9000 + Math.floor(Math.random() * 9000);
  const now = new Date().toTimeString().slice(0, 5);
  state[i] = { on: true, pid, text: "Since " + now };
  log(COMPONENTS[i].name, i === 2 ? "Logged in" : `Started${COMPONENTS[i].port ? " on port " + COMPONENTS[i].port : ""}, PID ${pid}`);
  render();
}
function stop(i) {
  if (i === 2) return;
  state[i] = { on: false, pid: null, text: "Since " + new Date().toTimeString().slice(0, 5) };
  log(COMPONENTS[i].name, "Stopped");
  render();
}
function log(src, msg) {
  LOGS.unshift([new Date().toTimeString().slice(0, 8), src, msg]);
  renderLogs();
}

function renderLogs() {
  $$("[data-logs]").forEach((box) => {
    const limit = +box.dataset.logs || 500;
    box.innerHTML = LOGS.slice(0, limit)
      .map(([t, s, m]) => `<li class="log-row" data-src="${s}"><time class="t">${t}</time><span class="src">${s}</span><span class="msg">${m}</span></li>`)
      .join("");
  });
}

function renderSettings() {
  let id = 0;
  $$("[data-settings]").forEach((box) => {
    box.innerHTML = SETTINGS.map(([title, rows]) => `
      <section class="group" id="set-${title.replace(/\W/g, "")}">
        <h3 class="group-title">${title}</h3>
        <div class="group-body">${rows.map(([k, label, v, w]) => {
          const fid = "f" + id++;
          if (k === "check") return `<label class="check"><input type="checkbox" ${v ? "checked" : ""}><span>${label}</span></label>`;
          if (k === "note") return `<p class="note">${label}</p>`;
          return `<div class="field ${w || ""}"><label for="${fid}">${label}</label><input id="${fid}" value="${v}" spellcheck="false"></div>`;
        }).join("")}</div>
      </section>`).join("");
  });
}

document.addEventListener("click", (e) => {
  const t = e.target.closest("[data-nav],[data-start],[data-stop],[data-switch],[data-theme-toggle],[data-back],[data-check],[data-install],[data-force],[data-force-confirm],[data-start-all],[data-quit],[data-save]");
  if (!t) return;
  const d = t.dataset;
  if (d.nav) go(d.nav);
  else if (d.start) start(+d.start);
  else if (d.stop) stop(+d.stop);
  else if (d.switch) state[+d.switch].on ? stop(+d.switch) : start(+d.switch);
  else if ("themeToggle" in d) document.documentElement.classList.toggle("dark");
  else if ("back" in d) go(previous);
  else if ("startAll" in d) state.forEach((s, i) => !s.on && start(i));
  else if ("check" in d) {
    $$("[data-update-text]").forEach((el) => (el.textContent = "TrayPilot 0.1.3 is available. Installing restarts the app; running components keep going."));
    $$("[data-install]").forEach((el) => (el.hidden = false));
  } else if ("install" in d) $$("[data-update-text]").forEach((el) => (el.textContent = "Downloading 0.1.3 and verifying signature…"));
  else if ("force" in d) $$("[data-force-panel]").forEach((el) => { el.hidden = !el.hidden; if (!el.hidden) el.scrollIntoView({ block: "nearest" }); });
  else if ("forceConfirm" in d) log("App", "Force quit requested (mockup: nothing stopped)");
  else if ("quit" in d) log("App", "Quit gracefully requested (mockup)");
  else if ("save" in d) {
    $$("[data-saved]").forEach((el) => { el.textContent = "Settings saved. They apply to future starts."; el.hidden = false; });
  }
});

document.addEventListener("keydown", (e) => {
  if (!e.ctrlKey) return;
  const map = { 1: "dashboard", 2: "logs", 3: "settings", 4: "write" };
  if (!e.shiftKey && map[e.key]) { e.preventDefault(); go(map[e.key]); }
  if (e.shiftKey && e.key.toLowerCase() === "f") { e.preventDefault(); go(page === "write" ? previous : "write"); }
});

// Mockup CSS sets display on many hooks; keep [hidden] winning.
document.head.insertAdjacentHTML("beforeend", "<style>[hidden]{display:none!important}button:disabled{opacity:.4;cursor:default;pointer-events:none}</style>");
if (matchMedia("(prefers-color-scheme: dark)").matches) document.documentElement.classList.add("dark");
renderLogs();
renderSettings();
render();
go("dashboard");
$$("[data-install],[data-force-panel],[data-saved]").forEach((el) => (el.hidden = true));
