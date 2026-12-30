// POZ2 bug desk: the private report form, and the project's GitHub issues. Plain DOM, no
// libraries. Whatever somebody else wrote reaches the page through textContent only.
(function () {
  "use strict";

  var MAX_FILES = 4;
  var MAX_IMAGE = 8 * 1024 * 1024;
  var MAX_DOC = 4 * 1024 * 1024;
  var IMAGE_TYPES = ["image/png", "image/jpeg", "image/webp"];
  var DOC_EXT = /\.(log|txt|coh2rep)$/i;

  function $(id) { return document.getElementById(id); }
  function el(tag, cls, text) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }
  function store(key, value) {
    try {
      if (value === undefined) return localStorage.getItem(key);
      localStorage.setItem(key, value);
    } catch (e) { /* private mode */ }
    return null;
  }

  // ---- Tabs ------------------------------------------------------------------
  var tabs = Array.prototype.slice.call(document.querySelectorAll(".tab[data-tab]"));
  function showTab(name, push) {
    tabs.forEach(function (t) {
      var on = t.getAttribute("data-tab") === name;
      t.setAttribute("aria-selected", on ? "true" : "false");
      var panel = $("tab-" + t.getAttribute("data-tab"));
      if (panel) panel.hidden = !on;
    });
    if (push) {
      try { history.replaceState(null, "", name === "report" ? location.pathname + location.search : "#" + name); } catch (e) { /* ignore */ }
    }
    if (name === "board") loadIssues();
  }
  tabs.forEach(function (t) {
    t.addEventListener("click", function () { showTab(t.getAttribute("data-tab"), true); });
  });

  // ---- Form prefill ------------------------------------------------------------
  var form = $("report-form");
  var params = new URLSearchParams(location.search);
  // The game's Report Bug button links here with ?build=0.65.0-abc1234&map=...&army=...
  // Army is a <select>: match its choices without case, and accept the game's faction
  // codes and long names too.
  var ARMY_ALIASES = {
    soviet: "Soviet", soviets: "Soviet",
    german: "Wehrmacht", wehrmacht: "Wehrmacht", ostheer: "Wehrmacht",
    aef: "USF", usf: "USF", "us forces": "USF",
    west_german: "OKW", okw: "OKW", "oberkommando west": "OKW",
    british: "British", "british forces": "British", ukf: "British"
  };
  function setField(el, v) {
    if (el.tagName !== "SELECT") { el.value = v; return; }
    var want = String(v).trim().toLowerCase();
    want = (ARMY_ALIASES[want] || want).toLowerCase();
    Array.prototype.some.call(el.options, function (o) {
      if ((o.value || o.text).toLowerCase() === want) { el.value = o.value || o.text; return true; }
      return false;
    });
  }
  ["build", "map", "army"].forEach(function (k) {
    var v = params.get(k);
    var max = k === "build" ? 64 : 80;
    if (v && form.elements[k]) setField(form.elements[k], v.slice(0, max));
  });
  if (params.get("build")) $("build-box").open = true;
  var savedName = store("poz2.reporter") || store("opencoh2.reporter");
  if (savedName) form.elements.reporter.value = savedName;

  // Character counters
  Array.prototype.forEach.call(document.querySelectorAll(".counter"), function (c) {
    var input = form.elements[c.getAttribute("data-for")];
    var max = parseInt(input.getAttribute("maxlength"), 10);
    function update() {
      var n = input.value.length;
      c.textContent = n ? n + " / " + max : "";
      c.classList.toggle("near", n > max * 0.9);
    }
    input.addEventListener("input", update);
    update();
  });

  // ---- Attachments ------------------------------------------------------------
  var files = []; // { file, url }
  var previews = $("previews");
  var drop = $("drop");
  var fileInput = $("file-input");

  function formatSize(n) {
    if (n >= 1024 * 1024) return (n / (1024 * 1024)).toFixed(1) + " MB";
    return Math.max(1, Math.round(n / 1024)) + " KB";
  }
  function isImage(f) { return IMAGE_TYPES.indexOf(f.type) >= 0; }

  function addFiles(list) {
    var problems = [];
    Array.prototype.forEach.call(list, function (f) {
      if (files.length >= MAX_FILES) { problems.push("Only " + MAX_FILES + " files per report."); return; }
      var name = f.name || "screenshot.png";
      if (isImage(f)) {
        if (f.size > MAX_IMAGE) { problems.push(name + " is over 8 MB."); return; }
      } else if (DOC_EXT.test(name)) {
        if (f.size > MAX_DOC) { problems.push(name + " is over 4 MB."); return; }
      } else {
        problems.push(name + ": only PNG, JPEG, WebP, .log, .txt and .coh2rep files.");
        return;
      }
      if (f.size === 0) { problems.push(name + " is empty."); return; }
      files.push({ file: f, name: name, url: isImage(f) ? URL.createObjectURL(f) : null });
    });
    renderPreviews();
    showError(problems.length ? problems.join(" ") : "");
  }

  function renderPreviews() {
    previews.textContent = "";
    files.forEach(function (entry, i) {
      var li = el("li", "preview");
      if (entry.url) {
        var img = el("img");
        img.src = entry.url;
        img.alt = "";
        var thumb = el("button", "thumb");
        thumb.type = "button";
        thumb.setAttribute("aria-label", "Look at " + entry.name);
        thumb.appendChild(img);
        thumb.addEventListener("click", function () { openLightbox(entry.url, entry.name, thumb); });
        li.appendChild(thumb);
      } else {
        var ext = (entry.name.split(".").pop() || "file").toUpperCase();
        li.appendChild(el("div", "doc", ext));
      }
      li.appendChild(el("span", "name", entry.name + " · " + formatSize(entry.file.size)));
      var rm = el("button", "remove", "×");
      rm.type = "button";
      rm.setAttribute("aria-label", "Remove " + entry.name);
      rm.addEventListener("click", function () {
        if (entry.url) URL.revokeObjectURL(entry.url);
        files.splice(i, 1);
        renderPreviews();
      });
      li.appendChild(rm);
      previews.appendChild(li);
    });
  }

  drop.addEventListener("click", function () { fileInput.click(); });
  drop.addEventListener("keydown", function (e) {
    if (e.key === "Enter" || e.key === " ") { e.preventDefault(); fileInput.click(); }
  });
  fileInput.addEventListener("change", function () { addFiles(fileInput.files); fileInput.value = ""; });
  ["dragenter", "dragover"].forEach(function (ev) {
    drop.addEventListener(ev, function (e) { e.preventDefault(); drop.classList.add("over"); });
  });
  ["dragleave", "drop"].forEach(function (ev) {
    drop.addEventListener(ev, function (e) { e.preventDefault(); drop.classList.remove("over"); });
  });
  drop.addEventListener("drop", function (e) { if (e.dataTransfer) addFiles(e.dataTransfer.files); });
  document.addEventListener("paste", function (e) {
    if ($("tab-report").hidden || !form.offsetParent) return;
    var items = (e.clipboardData && e.clipboardData.items) || [];
    var pasted = [];
    Array.prototype.forEach.call(items, function (it) {
      if (it.kind === "file") {
        var f = it.getAsFile();
        if (f) {
          if (!f.name || f.name === "image.png") {
            var ext = f.type === "image/jpeg" ? "jpg" : f.type === "image/webp" ? "webp" : "png";
            try { f = new File([f], "pasted-" + (files.length + pasted.length + 1) + "." + ext, { type: f.type }); } catch (err) { /* old browser */ }
          }
          pasted.push(f);
        }
      }
    });
    if (pasted.length) { e.preventDefault(); addFiles(pasted); }
  });

  // ---- Submit ------------------------------------------------------------------
  function showError(msg) {
    var box = $("form-error");
    box.textContent = msg || "";
    box.hidden = !msg;
  }

  form.addEventListener("submit", function (e) {
    e.preventDefault();
    showError("");
    var missing = [];
    ["title", "description"].forEach(function (k) {
      var input = form.elements[k];
      var bad = !input.value.trim();
      input.closest(".field").classList.toggle("invalid", bad);
      if (bad) missing.push(k === "title" ? "a short title" : "what happened");
    });
    if (missing.length) { showError("Please add " + missing.join(" and ") + "."); return; }

    var data = new FormData(form);
    files.forEach(function (entry) { data.append("files", entry.file, entry.name); });
    store("poz2.reporter", form.elements.reporter.value.trim());

    var btn = $("submit-btn");
    btn.disabled = true;
    btn.textContent = "Sending…";
    fetch("/api/reports", { method: "POST", body: data, credentials: "same-origin" })
      .then(function (res) {
        return res.json().catch(function () { return {}; }).then(function (body) { return { res: res, body: body }; });
      })
      .then(function (r) {
        if (r.res.ok && r.body.ok) {
          $("success-id").textContent = r.body.id;
          form.hidden = true;
          $("success").hidden = false;
          window.scrollTo(0, 0);
        } else if (r.res.status === 413) {
          showError("That upload is too big (20 MB total). Try fewer or smaller files.");
        } else {
          showError(r.body.error ? "Could not send: " + r.body.error : "Could not send (error " + r.res.status + ").");
        }
      })
      .catch(function () { showError("Network error. Check your connection and try again."); })
      .then(function () { btn.disabled = false; btn.textContent = "Send report"; });
  });

  $("another").addEventListener("click", function () {
    var keep = { reporter: form.elements.reporter.value, build: form.elements.build.value };
    form.reset();
    form.elements.reporter.value = keep.reporter;
    form.elements.build.value = keep.build;
    files.forEach(function (f) { if (f.url) URL.revokeObjectURL(f.url); });
    files = [];
    renderPreviews();
    Array.prototype.forEach.call(document.querySelectorAll(".counter"), function (c) { c.textContent = ""; });
    $("success").hidden = true;
    form.hidden = false;
  });
  $("view-board").addEventListener("click", function () { showTab("board", true); });

  // ---- Known issues -----------------------------------------------------------------
  var ISSUES_URL = "https://github.com/platoon-of-zeroes/poz2/issues/";
  var REFRESH_MS = 5 * 60 * 1000; // the server asks GitHub as often
  var issues = [];
  var board = null; // the last answer
  var filter = "all";
  var FIRST_ROWS = 25;
  var showAll = false;

  function relTime(iso) {
    var t = Date.parse(iso);
    if (isNaN(t)) return "at an unknown time";
    var s = Math.round((Date.now() - t) / 1000);
    if (s < 60) return "just now";
    if (s < 3600) return Math.floor(s / 60) + " min ago";
    if (s < 86400) return Math.floor(s / 3600) + " h ago";
    if (s < 86400 * 30) return Math.floor(s / 86400) + " d ago";
    return "on " + String(iso).slice(0, 10);
  }

  // Text and class of the status tag.
  function outcome(issue) {
    if (issue.state === "open") return ["Open", "st-open"];
    if (issue.state_reason === "completed") return ["Fixed", "st-fixed"];
    if (issue.state_reason === "not_planned") return ["Not planned", "st-closed"];
    if (issue.state_reason === "duplicate") return ["Duplicate", "st-closed"];
    return ["Closed", "st-closed"];
  }

  function issueRow(issue) {
    var number = Number(issue.number);
    var li = el("li", "card issue");
    var head = el("div", "card-head");
    head.appendChild(el("span", "card-id", "#" + number));
    var title = el("h3", "card-title");
    var link = el("a", null, issue.title);
    link.href = ISSUES_URL + number;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    title.appendChild(link);
    head.appendChild(title);
    var status = outcome(issue);
    head.appendChild(el("span", "tag " + status[1], status[0]));
    li.appendChild(head);
    if (issue.excerpt) li.appendChild(el("p", "card-text", issue.excerpt));

    var meta = el("p", "card-meta");
    var when = el("time", null, "Updated " + relTime(issue.updated_at));
    when.dateTime = issue.updated_at;
    when.title = String(issue.updated_at).replace("T", " ").replace("Z", " UTC");
    meta.appendChild(when);
    if (issue.comments) meta.appendChild(el("span", null, issue.comments + (issue.comments === 1 ? " comment" : " comments")));
    issue.labels.forEach(function (label) {
      var chip = el("span", "gh-label", label.name);
      if (/^[0-9a-f]{6}$/.test(label.color)) chip.style.setProperty("--label", "#" + label.color);
      meta.appendChild(chip);
    });
    li.appendChild(meta);
    return li;
  }

  function isOpen(issue) { return issue.state === "open"; }

  function matches(issue) {
    if (filter !== "all" && isOpen(issue) !== (filter === "open")) return false;
    var q = $("search").value.trim().toLowerCase();
    if (!q) return true;
    var labels = issue.labels.map(function (l) { return l.name; });
    return ["#" + issue.number, issue.title, issue.excerpt].concat(labels).join(" ").toLowerCase().indexOf(q) >= 0;
  }

  function boardStatus(shown) {
    if (!board.updated_at) return "The list has not arrived from GitHub yet. Use the link above, or try again in a few minutes.";
    var count = shown === issues.length ? issues.length + (issues.length === 1 ? " issue" : " issues") : shown + " of " + issues.length + " issues";
    return board.stale
      ? count + ". GitHub cannot be reached right now: this is the list as checked " + relTime(board.updated_at) + "."
      : count + ", checked " + relTime(board.updated_at) + ".";
  }

  function renderBoard() {
    if (!board) return; // still loading, and the status line says so
    var list = $("cards");
    list.textContent = "";
    var shown = issues.filter(matches);
    var rows = showAll ? shown : shown.slice(0, FIRST_ROWS);
    rows.forEach(function (issue) { list.appendChild(issueRow(issue)); });
    $("more").hidden = rows.length === shown.length;
    $("more").textContent = "Show all " + shown.length;
    $("board-status").textContent = boardStatus(shown.length);
  }

  function loadIssues() {
    fetch("/api/issues", { credentials: "same-origin" })
      .then(function (res) { if (!res.ok) throw new Error(res.status); return res.json(); })
      .then(function (answer) {
        board = answer;
        issues = answer.issues;
        $("badge").textContent = answer.updated_at ? String(issues.filter(isOpen).length) : "";
        renderBoard();
      })
      .catch(function () {
        if (!board) $("board-status").textContent = "Could not load the issues. Try again in a moment.";
      });
  }

  var pills = Array.prototype.slice.call(document.querySelectorAll(".pill"));
  pills.forEach(function (p) {
    p.addEventListener("click", function () {
      filter = p.getAttribute("data-filter");
      pills.forEach(function (o) { o.setAttribute("aria-pressed", o === p ? "true" : "false"); });
      renderBoard();
    });
  });
  $("search").addEventListener("input", renderBoard);
  $("more").addEventListener("click", function () {
    showAll = true;
    renderBoard();
    // The button is gone: the keyboard goes on with the first new row.
    $("cards").children[FIRST_ROWS].querySelector("a").focus({ preventScroll: true });
  });

  // ---- Lightbox ---------------------------------------------------------------------
  var lightbox = $("lightbox");
  var lightboxOpener = null;
  function openLightbox(src, caption, opener) {
    lightboxOpener = opener;
    $("lightbox-img").src = src;
    $("lightbox-img").alt = caption;
    $("lightbox-cap").textContent = caption;
    lightbox.hidden = false;
    $("lightbox-close").focus();
  }
  function closeLightbox() {
    lightbox.hidden = true;
    $("lightbox-img").removeAttribute("src");
    if (lightboxOpener) lightboxOpener.focus();
  }
  $("lightbox-close").addEventListener("click", closeLightbox);
  lightbox.addEventListener("click", function (e) { if (e.target === lightbox) closeLightbox(); });
  document.addEventListener("keydown", function (e) { if (e.key === "Escape" && !lightbox.hidden) closeLightbox(); });

  // ---- Start -------------------------------------------------------------------------
  showTab(location.hash === "#board" ? "board" : "report", false);
  if (location.hash !== "#board") loadIssues(); // for the number on the tab
  setInterval(function () { if (!document.hidden) loadIssues(); }, REFRESH_MS);
})();
