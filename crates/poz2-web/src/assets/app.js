// POZ2 Field Reports. Plain DOM, no libraries. Every user-supplied string reaches the
// page through textContent or attribute setters, never innerHTML.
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
    if (name === "board") loadReports();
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
        img.alt = entry.name;
        li.appendChild(img);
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
          refreshBadge();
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

  // ---- Board ---------------------------------------------------------------------
  var reports = [];
  var filter = "all";
  var STATUS_LABEL = { new: "New", triaged: "Triaged", in_progress: "In Progress", fixed: "Fixed", wontfix: "Won't Fix" };

  function relTime(iso) {
    var t = Date.parse(iso);
    if (isNaN(t)) return iso;
    var s = Math.round((Date.now() - t) / 1000);
    if (s < 60) return "just now";
    if (s < 3600) return Math.floor(s / 60) + " min ago";
    if (s < 86400) return Math.floor(s / 3600) + " h ago";
    if (s < 86400 * 30) return Math.floor(s / 86400) + " d ago";
    return iso.slice(0, 10);
  }

  function attachmentUrl(r, a) {
    return "/attachments/" + encodeURIComponent(r.id) + "/" + encodeURIComponent(a.filename);
  }

  function card(r) {
    var li = el("li", "card s-" + r.status);
    var head = el("div", "card-head");
    head.appendChild(el("span", "card-id", r.id));
    head.appendChild(el("h3", "card-title", r.title));
    head.appendChild(el("span", "tag st-" + r.status, STATUS_LABEL[r.status] || r.status));
    head.appendChild(el("span", "tag sv-" + String(r.severity).split(" ")[0], r.severity));
    li.appendChild(head);

    var meta = el("p", "card-meta");
    var bits = [r.category, "by " + r.reporter];
    if (r.army) bits.push(r.army);
    if (r.map) bits.push(r.map);
    if (r.build) bits.push("build " + r.build);
    bits.forEach(function (b, i) {
      if (i) meta.appendChild(el("span", "sep", "·"));
      meta.appendChild(document.createTextNode(b));
    });
    meta.appendChild(el("span", "sep", "·"));
    var time = el("time", null, relTime(r.created_at));
    time.dateTime = r.created_at;
    time.title = r.created_at.replace("T", " ").replace("Z", " UTC");
    meta.appendChild(time);
    li.appendChild(meta);

    if (r.bug_id || r.fixed_in || r.triage_note) {
      var fix = [];
      if (r.bug_id) fix.push("Tracked as " + r.bug_id);
      if (r.fixed_in) fix.push("fixed in " + String(r.fixed_in).slice(0, 12));
      if (r.triage_note) fix.push(r.triage_note);
      li.appendChild(el("p", "card-fix", fix.join(" · ")));
    }

    var det = el("details");
    var atts = r.attachments || [];
    det.appendChild(el("summary", null, "Details" + (atts.length ? " · " + atts.length + " attachment" + (atts.length > 1 ? "s" : "") : "")));
    var body = el("div", "body");
    body.appendChild(el("h4", null, "What happened"));
    body.appendChild(el("p", null, r.description));
    if (r.expected) {
      body.appendChild(el("h4", null, "Expected"));
      body.appendChild(el("p", null, r.expected));
    }
    var images = atts.filter(function (a) { return a.is_image; });
    var docs = atts.filter(function (a) { return !a.is_image; });
    if (images.length) {
      var thumbs = el("div", "thumbs");
      images.forEach(function (a) {
        var b = el("button", "thumb");
        b.type = "button";
        b.setAttribute("aria-label", "Open " + a.filename);
        var img = el("img");
        img.loading = "lazy";
        img.alt = a.filename;
        img.src = attachmentUrl(r, a);
        b.appendChild(img);
        b.addEventListener("click", function () { openLightbox(attachmentUrl(r, a), r.id + " · " + a.filename); });
        thumbs.appendChild(b);
      });
      body.appendChild(thumbs);
    }
    if (docs.length) {
      var ul = el("ul", "files");
      docs.forEach(function (a) {
        var item = el("li");
        var link = el("a", null, a.filename);
        link.href = attachmentUrl(r, a);
        link.setAttribute("download", a.filename);
        link.rel = "noopener";
        item.appendChild(link);
        item.appendChild(document.createTextNode(" (" + formatSize(a.size_bytes) + ")"));
        ul.appendChild(item);
      });
      body.appendChild(ul);
    }
    det.appendChild(body);
    li.appendChild(det);
    return li;
  }

  function matches(r) {
    if (filter === "new" && r.status !== "new") return false;
    if (filter === "progress" && r.status !== "triaged" && r.status !== "in_progress") return false;
    if (filter === "fixed" && r.status !== "fixed") return false;
    var q = $("search").value.trim().toLowerCase();
    if (!q) return true;
    return [r.id, r.title, r.description, r.expected, r.reporter, r.category, r.map, r.army, r.bug_id || "", r.triage_note || ""]
      .join(" ").toLowerCase().indexOf(q) >= 0;
  }

  function renderBoard() {
    var list = $("cards");
    list.textContent = "";
    var shown = reports.filter(matches);
    shown.forEach(function (r) { list.appendChild(card(r)); });
    $("board-status").textContent = reports.length === 0
      ? "No reports yet. Be the first!"
      : shown.length === 0 ? "No reports match." : shown.length + " of " + reports.length + " reports";
  }

  function setBadge(n) { $("badge").textContent = String(n); }

  function fetchReports() {
    return fetch("/api/reports", { credentials: "same-origin", cache: "no-store" })
      .then(function (res) { if (!res.ok) throw new Error(res.status); return res.json(); });
  }

  function loadReports() {
    fetchReports()
      .then(function (list) { reports = Array.isArray(list) ? list : []; setBadge(reports.length); renderBoard(); })
      .catch(function () { $("board-status").textContent = "Could not load reports. Try again in a moment."; });
  }

  function refreshBadge() {
    fetchReports().then(function (list) { if (Array.isArray(list)) setBadge(list.length); }).catch(function () {});
  }

  Array.prototype.forEach.call(document.querySelectorAll(".pill"), function (p) {
    p.addEventListener("click", function () {
      filter = p.getAttribute("data-filter");
      Array.prototype.forEach.call(document.querySelectorAll(".pill"), function (o) {
        o.setAttribute("aria-pressed", o === p ? "true" : "false");
      });
      renderBoard();
    });
  });
  $("search").addEventListener("input", renderBoard);

  // ---- Lightbox ---------------------------------------------------------------------
  var lightbox = $("lightbox");
  function openLightbox(src, caption) {
    $("lightbox-img").src = src;
    $("lightbox-img").alt = caption;
    $("lightbox-cap").textContent = caption;
    lightbox.hidden = false;
    $("lightbox-close").focus();
  }
  function closeLightbox() { lightbox.hidden = true; $("lightbox-img").removeAttribute("src"); }
  $("lightbox-close").addEventListener("click", closeLightbox);
  lightbox.addEventListener("click", function (e) { if (e.target === lightbox) closeLightbox(); });
  document.addEventListener("keydown", function (e) { if (e.key === "Escape" && !lightbox.hidden) closeLightbox(); });

  // ---- Start -------------------------------------------------------------------------
  showTab(location.hash === "#board" ? "board" : "report", false);
  refreshBadge();
  setInterval(function () {
    if (document.hidden) return;
    if (!$("tab-board").hidden) loadReports(); else refreshBadge();
  }, 60000);
})();
