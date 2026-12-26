// POZ2 leaderboards. Plain DOM, no libraries. Player names reach the page through
// textContent only.
(function () {
  "use strict";

  function $(id) { return document.getElementById(id); }
  function el(tag, cls, text) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }
  function clear(node) { while (node.firstChild) node.removeChild(node.firstChild); }
  function signed(n) { return n > 0 ? "+" + n : String(n); }

  var params = new URLSearchParams(location.search);
  var MODES = ["1v1", "2v2", "3v3", "4v4"];
  var view = {
    mode: MODES.indexOf(params.get("mode")) >= 0 ? params.get("mode") : "1v1",
    faction: params.get("army") || "",
    search: "",
    player: params.get("player") || ""
  };

  function remember() {
    var q = new URLSearchParams();
    q.set("mode", view.mode);
    if (view.faction) q.set("army", view.faction);
    if (view.player) q.set("player", view.player);
    try { history.replaceState(null, "", "/ladder?" + q); } catch (e) { /* ignore */ }
  }

  function load(path, query) {
    var q = new URLSearchParams();
    Object.keys(query).forEach(function (k) { if (query[k]) q.set(k, query[k]); });
    return fetch(path + "?" + q, { headers: { Accept: "application/json" } }).then(function (res) {
      if (res.status === 429) throw new Error("Too many requests. Try again in a minute.");
      if (!res.ok) throw new Error("The leaderboards cannot be read right now.");
      return res.json();
    });
  }

  // Only the newest answer counts: a slow one for an older question is dropped.
  var asked = { board: 0, matches: 0 };
  function latest(slot, promise, done, status) {
    var mine = ++asked[slot];
    promise.then(function (data) {
      if (asked[slot] === mine) done(data);
    }).catch(function (err) {
      if (asked[slot] !== mine) return;
      status.hidden = false;
      status.textContent = err.message;
    });
  }

  function playerButton(name) {
    var b = el("button", "player-link", name);
    b.type = "button";
    b.addEventListener("click", function () { showPlayer(name); });
    return b;
  }

  // What is known about a player beyond the rating. Older servers send none of it.
  function badges(row) {
    var list = [];
    function add(cls, text, title) {
      var b = el("span", "tag " + cls, text);
      b.title = title;
      list.push(b);
    }
    if (row.verified) add("verified", "\u2713 Verified", "Linked to a Steam account");
    if (row.country_code) add("country", row.country_code, "Country");
    if (row.coh2_imported_rank) add("coh2-rank", "CoH2 rank " + row.coh2_imported_rank, "Rank on the Company of Heroes 2 ladder");
    return list;
  }
  function globalElo(row) {
    return row.global_elo == null ? "" : String(Math.round(row.global_elo));
  }

  // ---- Leaderboard -------------------------------------------------------------
  function loadBoard() {
    var status = $("board-status");
    latest("board", load("/api/ladder", { mode: view.mode, faction: view.faction, search: view.search, limit: 100 }), function (data) {
      var body = $("board-rows");
      clear(body);
      data.rows.forEach(function (row) {
        var tr = el("tr");
        tr.appendChild(el("td", "num", row.position));
        var who = el("td", "who");
        who.appendChild(playerButton(row.name));
        badges(row).forEach(function (b) { who.appendChild(b); });
        tr.appendChild(who);
        tr.appendChild(el("td", null, row.army));
        var rank = el("td");
        rank.appendChild(el("span", "rank", row.rank));
        tr.appendChild(rank);
        tr.appendChild(el("td", "num elo", row.elo));
        tr.appendChild(el("td", "num", globalElo(row)));
        tr.appendChild(el("td", "num", row.wins + "\u2013" + row.losses));
        tr.appendChild(el("td", "num " + (row.streak > 0 ? "up" : row.streak < 0 ? "down" : ""), signed(row.streak)));
        body.appendChild(tr);
      });
      $("board-table").hidden = data.rows.length === 0;
      status.hidden = data.rows.length > 0;
      status.textContent = view.search
        ? "No " + view.mode + " player by that name."
        : "Nobody has finished a " + view.mode + " automatch here yet.";
    }, status);
  }

  // ---- Matches -----------------------------------------------------------------
  function matchCard(m) {
    var card = el("li", "card match");
    var head = el("div", "card-head");
    head.appendChild(el("span", "card-id", m.mode));
    head.appendChild(el("h3", "card-title", m.map));
    var length = Math.floor(m.duration_secs / 60) + ":" + String(m.duration_secs % 60).padStart(2, "0");
    head.appendChild(el("span", "tag", length));
    var when = el("time", "card-meta", new Date(m.ended_at).toLocaleString());
    when.dateTime = m.ended_at;
    head.appendChild(when);
    card.appendChild(head);
    var teams = el("div", "match-teams");
    [0, 1].forEach(function (team) {
      var won = m.winning_team === team;
      var side = el("div", "match-team" + (won ? " won" : ""));
      side.appendChild(el("p", "label", won ? "Victory" : "Defeat"));
      m.players.filter(function (p) { return p.team === team; }).forEach(function (p) {
        var line = el("p", "match-player");
        line.appendChild(playerButton(p.name));
        line.appendChild(el("span", "tag", p.army));
        if (p.party) line.appendChild(el("span", "tag", "Party"));
        line.appendChild(el("span", "num " + (p.elo_change < 0 ? "down" : "up"), p.elo + " (" + signed(p.elo_change) + ")"));
        side.appendChild(line);
      });
      teams.appendChild(side);
    });
    card.appendChild(teams);
    return card;
  }

  function showMatches(list, none) {
    var status = $("matches-status");
    var box = $("matches");
    clear(box);
    list.forEach(function (m) { box.appendChild(matchCard(m)); });
    status.hidden = list.length > 0;
    status.textContent = none;
  }

  function loadMatches() {
    var status = $("matches-status");
    $("player").hidden = !view.player;
    $("matches-heading").textContent = view.player ? "Matches of " + view.player : "Recent matches";
    if (!view.player) {
      latest("matches", load("/api/matches", { limit: 20 }), function (data) {
        showMatches(data.matches, "No matches yet.");
      }, status);
      return;
    }
    $("player-name").textContent = view.player;
    clear($("player-badges"));
    latest("matches", load("/api/ladder/player", { name: view.player }), function (data) {
      var box = $("player-ratings");
      clear(box);
      var about = $("player-badges");
      clear(about);
      if (data.ratings.length) {
        badges(data.ratings[0]).forEach(function (b) { about.appendChild(b); });
        if (globalElo(data.ratings[0])) about.appendChild(el("span", "elo", "Global Elo " + globalElo(data.ratings[0])));
      }
      data.ratings.forEach(function (row) {
        var card = el("div", "card");
        var head = el("div", "card-head");
        head.appendChild(el("span", "card-id", row.mode + " " + row.army));
        head.appendChild(el("span", "rank", row.rank));
        head.appendChild(el("span", "elo", row.elo + " Elo"));
        card.appendChild(head);
        card.appendChild(el("p", "card-meta", "#" + row.position + " of its board, " + row.wins + " won, " + row.losses + " lost"));
        box.appendChild(card);
      });
      if (!data.ratings.length) box.appendChild(el("p", "board-status", "No ratings under that name."));
      showMatches(data.matches, "No matches kept for this player.");
    }, status);
  }

  function showPlayer(name) {
    view.player = name;
    remember();
    loadMatches();
    if (name) $("player").scrollIntoView({ block: "start" });
  }

  // ---- Controls ----------------------------------------------------------------
  var pills = Array.prototype.slice.call(document.querySelectorAll("#modes .pill"));
  function showMode() {
    pills.forEach(function (p) {
      p.setAttribute("aria-pressed", p.getAttribute("data-mode") === view.mode ? "true" : "false");
    });
  }
  pills.forEach(function (p) {
    p.addEventListener("click", function () {
      view.mode = p.getAttribute("data-mode");
      showMode();
      remember();
      loadBoard();
    });
  });
  var faction = $("faction");
  faction.value = view.faction;
  if (faction.selectedIndex < 0) { faction.value = ""; view.faction = ""; }
  faction.addEventListener("change", function () {
    view.faction = faction.value;
    remember();
    loadBoard();
  });
  var typing = null;
  $("search").addEventListener("input", function (ev) {
    clearTimeout(typing);
    typing = setTimeout(function () {
      view.search = ev.target.value.trim();
      loadBoard();
    }, 300);
  });
  $("player-close").addEventListener("click", function () { showPlayer(""); });

  showMode();
  loadBoard();
  loadMatches();
})();
