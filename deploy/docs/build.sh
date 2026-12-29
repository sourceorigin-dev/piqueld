#!/usr/bin/env bash
set -euo pipefail

# Run at the checkout root. A local Git remote lets contributors verify tags offline.
channels=${1:?pass the directory containing stable.json and stable-notes.json}
remote=${2:-https://github.com/sourceorigin-dev/piqueld.git}
if [[ -d $remote ]]; then remote=$(realpath "$remote"); fi
output=$PWD/target/editions
mkdir -p target
work=$(mktemp -d "$PWD/target/editions.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
git init -q "$work/source"
releases="$work/releases"
jq -ers '
    .[0].version as $stable | .[1] |
    if .[0].version != $stable then
        error("stable.json and stable-notes.json disagree")
    elif any(.[]; .version.channel != "stable") then
        error("stable-notes.json contains a build outside the stable channel")
    else
        .[].version | [.number, .commit] | @tsv
    end
' "$channels/stable.json" "$channels/stable-notes.json" > "$releases"
read -r stable _ < "$releases"

stable_link='<a href="/">Stable</a>'
nightly_link='<a href="/nightly/">Nightly</a>'
editions=''
while read -r version commit; do
    if ! [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && $commit =~ ^[0-9a-f]{40}$ ]]; then
        echo "Invalid release version or commit in stable-notes.json: $version $commit" >&2
        exit 1
    fi
    editions+=" · <a href=\"/v$version/\">v$version</a>"
done < "$releases"

build_book() {
    local source=$1 prefix=$2 label=$3 links=$4
    local book="$work/public$prefix" rendered="$work/rendered$prefix"
    MDBOOK_OUTPUT__HTML__SITE_URL="$prefix" MDBOOK_OUTPUT__MARKDOWN='{}' \
        mdbook build "$source" --dest-dir "$rendered"
    mkdir -p "$book"
    cp -R "$rendered/html/." "$rendered/markdown/." "$book"
    local banner="<nav aria-label=\"Documentation versions\"><strong>$label</strong> · $links</nav>"
    find "$book" -name '*.html' -exec sed -i "s|<main>|<main>$banner|" {} +
    grep -q 'Documentation versions' "$book/index.html"
    {
        echo "# piqueld — $label"
        echo
        echo '> A Rust control plane for a single-node Docker Swarm.'
        sed -E '1d; s/^# /## /; s/README\.md\)/index.md)/g' "$source/docs/SUMMARY.md" |
            sed "s|](|](https://docs.piqueld.dev$prefix|g"
    } > "$book/llms.txt"
}

while read -r version commit; do
    git -C "$work/source" fetch -q --depth=1 "$remote" "refs/tags/v$version"
    if [[ $(git -C "$work/source" rev-parse 'FETCH_HEAD^{commit}') != "$commit" ]]; then
        echo "v$version does not match the expected commit $commit" >&2
        exit 1
    fi
    mkdir "$work/$version"
    git -C "$work/source" archive "$commit" book.toml docs apps/piqueld/piqueld.service apps/piqueld-ui/assets |
        tar -x -C "$work/$version"
    sed -i '/^edit-url-template =/d' "$work/$version/book.toml"
    find "$work/$version/docs" -name '*.md' -exec sed -E -i \
        -e "s#(https://github[.]com/sourceorigin-dev/piqueld/(blob|tree)/)main/#\\1$commit/#g" \
        -e "s#(https://raw[.]githubusercontent[.]com/sourceorigin-dev/piqueld/)main/#\\1$commit/#g" {} +
    if [[ $version == "$stable" ]]; then
        build_book "$work/$version" / "Stable $version" "$nightly_link$editions"
    fi
    build_book "$work/$version" "/v$version/" "Version $version" "$stable_link · $nightly_link"
done < "$releases"
build_book . /nightly/ 'Nightly · may include unreleased changes' "$stable_link$editions"
sed -i 's|<strong>Stable [^<]*</strong>|<strong>Page or version unavailable</strong> · <a href="/">Stable</a>|' "$work/public/404.html"

grep -q 'Page or version unavailable' "$work/public/404.html"
(
    cd "$work/public"
    cat > robots.txt <<'EOF'
User-agent: OAI-SearchBot
User-agent: ChatGPT-User
Allow: /

Sitemap: https://docs.piqueld.dev/sitemap.xml
EOF
    shopt -s globstar
    echo '<?xml version="1.0" encoding="UTF-8"?>'
    echo '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">'
    for chapter in **/*.md; do
        [[ $chapter != *[!a-zA-Z0-9._/-]* ]] || { echo "Unsupported chapter path: $chapter" >&2; exit 1; }
        page=${chapter%.md}.html
        sed -i "s|</head>|<link rel=\"alternate\" type=\"text/markdown\" href=\"/$chapter\"></head>|" "$page"
        case "$page" in
            v[0-9]*/*) continue ;;
            index.html|*/index.html) page=${page%index.html} ;;
        esac
        printf '  <url><loc>https://docs.piqueld.dev/%s</loc></url>\n' "$page"
    done
    echo '</urlset>'
) > "$work/public/sitemap.xml"
rm -rf "$output"
mv "$work/public" "$output"
