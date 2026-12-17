# The release summary escapes these characters outside inline code, and
# starts each highlight with a bold feature name.
def plain:
  gsub("`(?<code>[^`]+)`|\\*\\*(?<bold>[^*]+)\\*\\*|&(?<entity>amp|lt|gt|#64|#91|#58);";
    if .code then .code
    elif .bold then .bold | plain
    else {"amp":"&", "lt":"<", "gt":">", "#64":"@", "#91":"[", "#58":":"}[.entity] end);

# A bullet of a summary or of GitHub's list of pull requests, as plain text,
# with a highlight's bold feature name as its label.
def change:
  sub("\\A[*-] "; "")
  | sub("\\A\\*\\*(?<name>[^*]+?)[:.]?\\*\\*\\s*[:.—–-]?\\s+"; "\(.name): ")
  | sub(" by @[^ ]+ in https://github.com/[^ ]+/pull/(?<pr>[0-9]+)\\z"; " (#\(.pr))")
  | plain;

# Whether a line starts a list item.
def item: test("^([*-]|[0-9]+[.)]) ");

# The lines of a summary or of GitHub's list, without the list's headings,
# new contributors and comparison link.
def lines:
  (split("\n## New Contributors")[0] // "") | split("\n")[] | gsub("^\\s+|\\s+$"; "")
  | select(length > 0 and . != "## What's Changed" and (startswith("**Full Changelog**") | not));

# A summary keeps GitHub's list under a collapsed full changelog; without one
# the body is that list.
(.body // "" | gsub("\r\n"; "\n") | split("<details>\n<summary>Full changelog</summary>"))
  as [$summary, $changelog]
| {
  $version,
  # Each item collects its wrapped lines, and its code blocks a line at a
  # time, before it becomes plain text.
  sections: (reduce ($summary // "" | lines) as $line ({sections: [], code: false};
    (.sections | length > 0 and (.[-1].changes | length) > 0) as $open
    | if $line | startswith("```") then
      .code |= not
    elif .code and $open then
      .sections[-1].changes[-1] += "\n" + $line
    elif (.code | not) and ($line | test("^#{2,} ")) then
      .sections += [{heading: ($line | sub("^#+ "; "")), changes: []}]
    elif $line | startswith("**Other fixes and performance improvements**") then
      .sections += [{heading: $line, changes: []}]
    elif (.code | not) and $open and ($line | item | not) then
      .sections[-1].changes[-1] += " " + $line
    else
      (if .sections == [] then .sections = [{changes: []}] else . end)
      | .sections[-1].changes += [$line]
    end)
    | .sections | map((if .heading then .heading |= plain else . end) | .changes |= map(change)))
}
+ if $changelog then
    {changelog: [$changelog | lines | select(item) | change]}
  else {} end
