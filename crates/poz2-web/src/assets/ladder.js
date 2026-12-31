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
  // "#1": the place on a board. The rank level (1 to 20) is written "Lv 15 Lieutenant".
  function place(position) {
    return el("span", "place" + (position <= 3 ? " place-" + position : ""), "#" + position);
  }
  // As poz2_net::rank_title has them.
  function levelTitle(level) {
    if (level <= 3) return "Recruit";
    if (level <= 7) return "Private";
    if (level <= 10) return "Corporal";
    if (level <= 13) return "Sergeant";
    if (level <= 16) return "Lieutenant";
    if (level <= 18) return "Captain";
    return level === 19 ? "Major" : "Colonel";
  }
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

  // A profile's heading: the name with the tag beside it, quietly where nobody shares the name.
  function showName(name, plain, tag) {
    var head = $("player-name");
    var mark = tag ? "#" + tag : "";
    // A name with the long form of the tag stays as it is.
    var short = mark && (name === plain || name === plain + mark);
    head.textContent = short ? plain : name;
    if (short) {
      var after = el("span", "player-tag", mark);
      after.title = "Tells this player apart from others of the same name";
      head.appendChild(after);
    }
  }

  // Several players have the name asked for. Whoever has no tag cannot be asked for alone.
  function candidateCard(who) {
    var card = el("div", "card player-badges");
    card.appendChild(who.player_id ? playerButton(who.name) : el("span", null, who.name));
    badges(who).forEach(function (b) { card.appendChild(b); });
    card.appendChild(el("span", "elo", who.global_elo == null ? "No automatch yet" : "Global Elo " + globalElo(who)));
    return card;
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
    if (row.coh2_imported_rank) add("coh2-rank", "CoH2 R" + row.coh2_imported_rank, "Rank " + row.coh2_imported_rank + " on the Company of Heroes 2 ladder");
    if (row.coh2_seed) {
      add("seed", "CoH2 seed", "Elo and rank come from the CoH2 standings until the first automatch here");
      add("seed", "0 POZ2", "No automatch finished in this queue here yet");
    }
    return list;
  }
  function globalElo(row) {
    return row.global_elo == null ? "" : String(Math.round(row.global_elo));
  }

  // Players no board can show yet: linked, but without a finished automatch here or any CoH2
  // standings to start from.
  function showNewcomers(players) {
    var list = $("newcomer-list");
    clear(list);
    players.forEach(function (player) {
      var item = el("li", "player-badges");
      item.appendChild(playerButton(player.name));
      badges(player).forEach(function (b) { item.appendChild(b); });
      list.appendChild(item);
    });
    $("newcomers").hidden = players.length === 0;
  }

  // ---- Leaderboard -------------------------------------------------------------
  function loadBoard() {
    var status = $("board-status");
    latest("board", load("/api/ladder", { mode: view.mode, faction: view.faction, search: view.search, limit: 100 }), function (data) {
      var body = $("board-rows");
      clear(body);
      data.rows.forEach(function (row) {
        var tr = el("tr", "player-row" + (row.coh2_seed ? " seeded" : ""));
        // The name is a button for the keyboard; the mouse may hit the row anywhere.
        tr.addEventListener("click", function (ev) {
          if (!ev.target.closest("button")) showPlayer(row.name);
        });
        var at = el("td", "num");
        at.appendChild(place(row.position));
        tr.appendChild(at);
        var who = el("td", "who");
        who.appendChild(playerButton(row.name));
        badges(row).forEach(function (b) { who.appendChild(b); });
        tr.appendChild(who);
        tr.appendChild(el("td", null, row.army));
        var rank = el("td");
        rank.appendChild(el("span", "rank", row.rank));
        rank.title = levelTitle(row.rank);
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
        : "Nobody has finished a " + view.mode + " automatch here yet, or linked CoH2 standings.";
      showNewcomers(data.newcomers || []);
    }, status);
  }

  // ---- Matches -----------------------------------------------------------------
  function matchHead(mode, map, durationSecs, ended, game) {
    var head = el("div", "card-head");
    head.appendChild(el("span", "card-id", mode));
    head.appendChild(el("h3", "card-title", map));
    if (game) head.appendChild(el("span", "tag game-" + game.toLowerCase(), game));
    var length = Math.floor(durationSecs / 60) + ":" + String(durationSecs % 60).padStart(2, "0");
    head.appendChild(el("span", "tag", length));
    var when = el("time", "card-meta", ended.toLocaleString());
    when.dateTime = ended.toISOString();
    head.appendChild(when);
    return head;
  }

  // `game` tags the match where matches of both games are listed.
  function matchCard(m, game) {
    var card = el("li", "card match");
    card.appendChild(matchHead(m.mode, m.map, m.duration_secs, new Date(m.ended_at), game));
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

  // A CoH2 match, known from the player's side only.
  function coh2Card(m) {
    var card = el("li", "card match");
    card.appendChild(matchHead(m.mode, m.map_name, m.duration_secs, new Date(m.finished_epoch_secs * 1000), "CoH2"));
    var side = el("div", "match-team coh2-side" + (m.won ? " won" : ""));
    side.appendChild(el("p", "label", m.won ? "Victory" : "Defeat"));
    var line = el("p", "match-player");
    line.appendChild(el("span", "tag", m.army));
    side.appendChild(line);
    card.appendChild(side);
    return card;
  }

  // Both games' matches in one list, newest first.
  function playerMatches(poz2, coh2) {
    var all = poz2.map(function (m) {
      return { at: Date.parse(m.ended_at), card: matchCard(m, "POZ2") };
    }).concat(coh2.map(function (m) {
      return { at: m.finished_epoch_secs * 1000, card: coh2Card(m) };
    }));
    all.sort(function (a, b) { return b.at - a.at; });
    return all.map(function (m) { return m.card; });
  }

  function showCoh2(boards) {
    var body = $("coh2-rows");
    clear(body);
    boards.forEach(function (b) {
      var tr = el("tr");
      tr.appendChild(el("td", null, b.mode));
      tr.appendChild(el("td", null, b.army));
      var rank = el("td");
      if (b.rank) rank.appendChild(el("span", "rank", b.rank));
      else rank.textContent = b.best_rank ? "Best " + b.best_rank : "\u2013";
      if (b.best_rank) rank.title = "Best rank held: " + b.best_rank;
      tr.appendChild(rank);
      tr.appendChild(el("td", "num", b.leaderboard_rank ? "#" + b.leaderboard_rank : "\u2013"));
      tr.appendChild(el("td", "num", b.wins + "\u2013" + b.losses));
      tr.appendChild(el("td", "num", Math.round(100 * b.wins / (b.wins + b.losses)) + "%"));
      tr.appendChild(el("td", "num " + (b.streak > 0 ? "up" : b.streak < 0 ? "down" : ""), signed(b.streak)));
      tr.appendChild(el("td", "num", b.drops));
      body.appendChild(tr);
    });
    $("coh2").hidden = boards.length === 0;
  }

  function showMatches(cards, none) {
    var status = $("matches-status");
    var box = $("matches");
    clear(box);
    cards.forEach(function (card) { box.appendChild(card); });
    status.hidden = cards.length > 0;
    status.textContent = none;
  }

  function loadMatches() {
    var status = $("matches-status");
    $("player").hidden = !view.player;
    $("matches-heading").textContent = view.player ? "Matches of " + view.player : "Recent matches";
    if (!view.player) {
      latest("matches", load("/api/matches", { limit: 20 }), function (data) {
        showMatches(data.matches.map(function (m) { return matchCard(m); }), "No matches yet.");
      }, status);
      return;
    }
    showName(view.player);
    clear($("player-badges"));
    clear($("player-ratings"));
    showCoh2([]);
    latest("matches", load("/api/ladder/player", { name: view.player }), function (data) {
      var box = $("player-ratings");
      clear(box);
      var about = $("player-badges");
      clear(about);
      if (data.candidates && data.candidates.length) {
        about.appendChild(el("span", null, "Several players have this name. Which one do you mean?"));
        data.candidates.forEach(function (who) { box.appendChild(candidateCard(who)); });
        showCoh2([]);
        showMatches([], "Choose a player to see their matches.");
        return;
      }
      showName(data.name || view.player, data.display_name, data.discriminator);
      if (data.best_position) {
        about.appendChild(place(data.best_position.position));
        about.appendChild(el("span", null, "in " + data.best_position.mode + " " + data.best_position.army));
      }
      if (data.ratings.length) {
        badges(data.ratings[0]).forEach(function (b) { about.appendChild(b); });
        if (globalElo(data.ratings[0])) about.appendChild(el("span", "elo", "Global Elo " + globalElo(data.ratings[0])));
      } else if (data.player) {
        badges(data.player).forEach(function (b) { about.appendChild(b); });
        if (data.player.coh2_imported_elo) about.appendChild(el("span", "elo", "Starting Elo " + Math.round(data.player.coh2_imported_elo)));
      }
      data.ratings.forEach(function (row) {
        var card = el("div", "card");
        var head = el("div", "card-head");
        head.appendChild(el("span", "card-id", row.mode + " " + row.army));
        card.appendChild(head);
        var line = el("p", "standing");
        line.appendChild(place(row.position));
        line.appendChild(el("span", "elo", row.elo.toLocaleString("en-US") + " ELO"));
        line.appendChild(el("span", null, "Lv " + row.rank + " " + levelTitle(row.rank)));
        card.appendChild(line);
        card.appendChild(el("p", "card-meta", row.wins + " won, " + row.losses + " lost"));
        box.appendChild(card);
      });
      if (!data.ratings.length) {
        box.appendChild(el("p", "board-status", data.player ? "No POZ2 automatch finished yet." : "No ratings under that name."));
      }
      showCoh2(data.coh2_boards || []);
      showMatches(playerMatches(data.matches, data.coh2_recent_matches || []), "No matches kept for this player.");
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
