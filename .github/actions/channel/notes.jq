# The release summary escapes these characters outside inline code.
def plain:
  gsub("`(?<code>[^`]+)`|&(?<entity>amp|lt|gt|#64|#91|#58);";
    .code // {"amp":"&", "lt":"<", "gt":">", "#64":"@", "#91":"[", "#58":":"}[.entity]);

# Without a summary the release body is GitHub's list of pull requests.
def lines:
  .body | select(length > 0) | gsub("\r\n"; "\n")
  | split("<details>\n<summary>Full changelog</summary>")[0]
  | split("\n")[] | gsub("^\\s+|\\s+$"; "")
  | select(length > 0 and . != "## What's Changed" and (startswith("**Full Changelog**") | not));

{
  $version,
  sections: (reduce lines as $line ([];
    if $line | startswith("## ") then
      . + [{heading: ($line | ltrimstr("## ") | plain), changes: []}]
    elif $line | startswith("**Other fixes and performance improvements**") then
      . + [{heading: ($line | gsub("\\*\\*"; "")), changes: []}]
    else
      if length == 0 then [{changes: []}] else . end
      | .[-1].changes += [($line | sub("^[*-] "; "")
          | sub(" by @[^ ]+ in https://github.com/[^ ]+/pull/(?<pr>[0-9]+)$"; " (#\(.pr))")
          | plain)]
    end))
}
