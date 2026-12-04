#!/bin/sh
# One provider's last eight days of model calls, as tab-separated lines, for the popup's insights. Only numbers,
# model ids, project folders and the first words of a tool's argument leave here: never a prompt or a reply.
#   T  session  id  time  model  fresh  read  out  project  tools  write  write1h  cost
#                                                                   one model call. fresh: input not read from cache,
#                                                                   of which `write` was written to it (`write1h` to
#                                                                   Anthropic's 1-hour cache); cost: USD, where the
#                                                                   agent records it (Grok, OpenCode), else empty
#   P  session  time                                                one prompt the person typed
#   L  time  percent  resets                                         a weekly-limit reading (Codex logs)
# time: ISO, epoch seconds or epoch ms; tools: "name arg", the ones this call asked for, joined by \037 (a
# command may itself hold " | ").
# Plain POSIX awk (match, substr, index), so it runs with BWK awk, mawk and gawk alike.
DAYS=8
H=$HOME

# Shared awk functions: a number or string field of the line ($0, or `s`), and a tool's argument: a command's
# first 60 characters (after a leading `cd …&&`), a path's last 60 (its file name).
LIB='
function num(s, k) { if (match(s, "\"" k "\":[0-9]+")) return substr(s, RSTART + length(k) + 3, RLENGTH - length(k) - 3) + 0; return 0 }
function str(s, k) { if (match(s, "\"" k "\":\"[^\"]*\"")) return substr(s, RSTART + length(k) + 4, RLENGTH - length(k) - 5); return "" }
function arg(s,   a, esc) {
  if (match(s, "(command|cmd|CommandLine|file_path|filePath|AbsolutePath|target_file|path|pattern|query|url)[\\\\\"]*[ ]*:[ ]*[\\\\\"]+([^\"\\\\]|\\\\.)+")) {
    # Inside a JSON-encoded string (Codex tool arguments) the value ends at the first \" not itself escaped.
    a = substr(s, RSTART, RLENGTH); match(a, /^[^:]*:[ ]*[\\"]+/); esc = substr(a, 1, RLENGTH) ~ /\\/
    a = substr(a, RLENGTH + 1); if (esc && match(a, /[^\\]\\"/)) a = substr(a, 1, RSTART)
    gsub(/\\+"/, "\"", a); gsub(/\\+[nt]/, " ", a); sub(/\\+$/, "", a)
    sub(/^cd [^ ;&]+ *(&&|;) */, "", a)
    return a ~ /^[~\/]/ && length(a) > 60 ? substr(a, length(a) - 59) : substr(a, 1, 60)
  }
  return ""
}
function tab(s) { gsub(/[\t\r\n]/, " ", s); return s }
'

case "$1" in
claude)
  # A reply is written as one line per content block, all with the same message id: the mod merges them.
  find "$H/.claude/projects" -type f -name '*.jsonl' -mtime -$DAYS -exec awk "$LIB"'
    /"type":"assistant"/ && /"usage"/ {
      id = ""; if (match($0, /"id":"msg_[^"]*"/)) id = substr($0, RSTART + 6, RLENGTH - 7)
      tools = ""; s = $0
      while (match(s, /"type":"tool_use","id":"[^"]*","name":"[^"]*"/)) {
        t = substr(s, RSTART, RLENGTH); sub(/.*"name":"/, "", t); sub(/"$/, "", t)
        s = substr(s, RSTART + RLENGTH); a = index(s, "\"type\":\"tool_use\"")
        tools = tools (tools == "" ? "" : "\037") t " " arg(a ? substr(s, 1, a) : s)
      }
      u = substr($0, index($0, "\"usage\""))
      w = num(u, "cache_creation_input_tokens")
      printf "T\t%s\t%s\t%s\t%s\t%d\t%d\t%d\t%s\t%s\t%d\t%d\t\n", FILENAME, id, str($0, "timestamp"), str($0, "model"),
        num(u, "input_tokens") + w, num(u, "cache_read_input_tokens"), num(u, "output_tokens"),
        str($0, "cwd"), tab(tools), w, num(u, "ephemeral_1h_input_tokens")
      next
    }
    /"type":"user"/ && !/"tool_result"/ && !/"isMeta":true/ && !/"isSidechain":true/ {
      printf "P\t%s\t%s\n", FILENAME, str($0, "timestamp")
    }' {} + 2>/dev/null
  ;;
codex)
  # Each token_count is one model call (a repeat with the same running total is a limits update, not a call).
  # Its rate_limits are the weekly readings the bars need, back as far as the logs go.
  find "$H/.codex/sessions" -type f -name '*.jsonl' -mtime -$DAYS -exec awk "$LIB"'
    FNR == 1 { cwd = ""; model = ""; tools = ""; total = -1 }
    /"type":"session_meta"/ || /"type":"turn_context"/ { c = str($0, "cwd"); if (c != "") cwd = c; m = str($0, "model"); if (m != "") model = m }
    # A turn the person started: older logs say user_message, today'"'"'s task_started.
    /"type":"(user_message|task_started)"/ { printf "P\t%s\t%s\n", FILENAME, str($0, "timestamp") }
    /"type":"(function_call|custom_tool_call)"/ { tools = tools (tools == "" ? "" : "\037") str($0, "name") " " arg($0) }
    /"type":"token_count"/ {
      for (i = 1; i <= 2; i++) {
        k = i == 1 ? "primary" : "secondary"; p = index($0, "\"" k "\":{")
        if (!p) continue
        w = substr($0, p); w = substr(w, 1, index(w, "}"))
        if (num(w, "window_minutes") != 10080 || !match(w, /"used_percent":[0-9.]+/)) continue
        pct = substr(w, RSTART + 15, RLENGTH - 15)
        printf "L\t%s\t%s\t%d\n", str($0, "timestamp"), pct, num(w, "resets_at")
      }
      p = index($0, "\"last_token_usage\""); if (!p) next
      t = num(substr($0, index($0, "\"total_token_usage\"")), "total_tokens"); if (t == total) next
      total = t; u = substr($0, p); input = num(u, "input_tokens"); cached = num(u, "cached_input_tokens")
      printf "T\t%s\t\t%s\t%s\t%d\t%d\t%d\t%s\t%s\t%d\t0\t\n", FILENAME, str($0, "timestamp"), model, input - cached, cached,
        num(u, "output_tokens"), cwd, tab(tools), num(u, "cache_write_input_tokens")
      tools = ""
    }' {} + 2>/dev/null
  ;;
grok)
  # A turn_completed sums every model call of one prompt: an aggregate, marked by an empty id of "*".
  find "$H/.grok/sessions" -type f -name 'updates.jsonl' -mtime -$DAYS -exec awk "$LIB"'
    FNR == 1 { tools = ""; cwd = FILENAME; sub(/\/[^\/]*\/updates\.jsonl$/, "", cwd); sub(/.*\//, "", cwd); gsub(/%2F/, "/", cwd) }
    /"sessionUpdate":"tool_call"/ { tools = tools (tools == "" ? "" : "\037") str($0, "title") " " arg($0) }
    /"sessionUpdate":"turn_completed"/ && /"usage"/ {
      u = substr($0, index($0, "\"usage\"")); m = ""
      if (match(u, /"modelUsage":\{"[^"]*"/)) { m = substr(u, RSTART, RLENGTH); sub(/.*\{"/, "", m); sub(/"$/, "", m) }
      ts = num($0, "timestamp")
      printf "P\t%s\t%d\n", FILENAME, ts
      # Its cost comes in ticks of 10^-10 USD.
      printf "T\t%s\t*\t%d\t%s\t%d\t%d\t%d\t%s\t%s\t%d\t0\t%.6f\n", FILENAME, ts, m, num(u, "inputTokens") - num(u, "cachedReadTokens"),
        num(u, "cachedReadTokens"), num(u, "outputTokens"), cwd, tab(tools), num(u, "cacheCreationTokens"), num(u, "costUsdTicks") / 1e10
      tools = ""
    }' {} + 2>/dev/null
  ;;
antigravity)
  # Its project is in its prompt history, by conversation id; each step with tokens is one model call.
  B="$H/.gemini/antigravity-cli"
  find "$B/brain" -type f -path '*/logs/transcript.jsonl' -mtime -$DAYS -print 2>/dev/null |
    awk -v hist="$B/history.jsonl" "$LIB"'
    BEGIN { while ((getline l < hist) > 0) { c = str(l, "conversationId"); w = str(l, "workspace"); if (c != "" && w != "") ws[c] = w } }
    { files[++n] = $0 }
    END {
      for (i = 1; i <= n; i++) {
        f = files[i]; conv = f; sub(/\/\.system_generated\/.*/, "", conv); sub(/.*\//, "", conv); model = ""
        while ((getline l < f) > 0) {
          if (l ~ /"type":"USER_INPUT"/) {
            # Its steps name no model: a prompt says when the person picked one ("Gemini 4 Hydrogen (Medium)").
            k = index(l, "Model Selection` from ")
            if (k) {
              m = substr(l, k + 22); k = index(m, " to ")
              if (k) { m = substr(m, k + 4); k = index(m, ". "); model = k ? substr(m, 1, k - 1) : m; sub(/[<\\].*$/, "", model) }
            }
            printf "P\t%s\t%s\n", conv, str(l, "created_at"); continue
          }
          if (l !~ /"input_tokens":/) continue
          tools = ""; s = l
          while (match(s, /"name":"[^"]*"/)) {
            t = substr(s, RSTART + 8, RLENGTH - 9); s = substr(s, RSTART + RLENGTH); a = index(s, "\"name\":\"")
            tools = tools (tools == "" ? "" : "\037") t " " arg(a ? substr(s, 1, a) : s)
          }
          printf "T\t%s\t\t%s\t%s\t%d\t%d\t%d\t%s\t%s\t0\t0\t\n", conv, str(l, "created_at"), model, num(l, "input_tokens"),
            num(l, "cache_read_tokens"), num(l, "output_tokens"), ws[conv], tab(tools)
        }
        close(f)
      }
    }'
  ;;
opencode)
  # OpenCode v2's messages (v1 keeps only older sessions). Read-only, so no empty database is ever created.
  DB="$H/.local/share/opencode/opencode.db"
  [ -f "$DB" ] || exit 0
  SINCE=$(( ($(date +%s) - DAYS * 86400) * 1000 ))
  sqlite3 -readonly -separator '	' "$DB" "
    select 'T', m.session_id, m.id, m.time_created, coalesce(json_extract(m.data,'$.model.id'),''),
      coalesce(json_extract(m.data,'$.tokens.input'),0) + coalesce(json_extract(m.data,'$.tokens.cache.write'),0),
      coalesce(json_extract(m.data,'$.tokens.cache.read'),0),
      coalesce(json_extract(m.data,'$.tokens.output'),0) + coalesce(json_extract(m.data,'$.tokens.reasoning'),0),
      coalesce(s.directory,''),
      coalesce((select group_concat(name || ' ' || case when a like '/%' then substr(a, -60) else substr(a, 1, 60) end, char(31))
        from (select json_extract(c.value,'$.name') as name, replace(replace(coalesce(json_extract(c.value,'$.state.input.command'),
            json_extract(c.value,'$.state.input.path'), json_extract(c.value,'$.state.input.filePath'),
            json_extract(c.value,'$.state.input.pattern'), ''), char(9),' '), char(10),' ') as a
          from json_each(m.data,'$.content') c where json_extract(c.value,'$.type') = 'tool')), ''),
      coalesce(json_extract(m.data,'$.tokens.cache.write'),0), 0, coalesce(json_extract(m.data,'$.cost'),'')
    from session_message m left join session_v2 s on s.id = m.session_id
    where m.type = 'assistant' and m.time_created >= $SINCE;
    select 'P', session_id, time_created from session_message where type = 'user' and time_created >= $SINCE;" 2>/dev/null
  ;;
esac
exit 0
