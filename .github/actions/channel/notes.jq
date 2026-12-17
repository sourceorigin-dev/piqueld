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
  sub("^[*-] "; "")
  | sub("^\\*\\*(?<name>[^*]+?):?\\*\\*:? "; "\(.name): ")
  | sub(" by @[^ ]+ in https://github.com/[^ ]+/pull/(?<pr>[0-9]+)$"; " (#\(.pr))")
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
  sections: (reduce ($summary // "" | lines) as $line ([];
    if $line | test("^#{2,} ") then
      . + [{heading: ($line | sub("^#+ "; "") | plain), changes: []}]
    elif $line | startswith("**Other fixes and performance improvements**") then
      . + [{heading: ($line | plain), changes: []}]
    elif $line | startswith("```") then
      .
    elif ($line | item | not) and length > 0 and (.[-1].changes | length) > 0 then
      .[-1].changes[-1] += " " + ($line | plain)
    else
      if length == 0 then [{changes: []}] else . end
      | .[-1].changes += [$line | change]
    end))
}
+ if $changelog then
    {changelog: [$changelog | lines | select(item) | change]}
  else {} end
