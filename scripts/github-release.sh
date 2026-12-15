#!/usr/bin/env bash
# Publish the archive and checksums once, with the channel's summary above GitHub's PR list.
set -euo pipefail

channel=$1
feed="target/dist/$channel.json"
tag="v$(jq -er .version.number "$feed")"
commit=$(jq -er .version.commit "$feed")
previous=${2:-}
create=(--verify-tag)
delete=()
if [[ $channel == nightly ]]; then
    create=(--target "$commit" --prerelease --latest=false)
    delete=(--cleanup-tag)
fi

if [[ $(gh release view "$tag" --json isDraft --jq .isDraft 2>/dev/null) == true ]]; then
    gh release delete "$tag" --yes "${delete[@]}"
fi
if gh release view "$tag" >/dev/null 2>&1; then
    echo "$tag is already published"
    exit 0
fi

if [[ -n $previous ]] && ! gh release view "$previous" >/dev/null 2>&1; then
    echo "::warning::couldn't read the release $previous, so the notes start at the last stable release"
    previous=''
fi
if [[ -z $previous ]]; then
    previous=$(gh release list --exclude-pre-releases --exclude-drafts --limit 1 \
        --json tagName --jq '.[0].tagName // empty')
fi
summary="releases/$tag.md"
if [[ $channel == nightly ]]; then
    summary=$(mktemp)
    if [[ -n $previous ]] && ! target/debug/xtask release-notes "$previous" --nightly >"$summary"; then
        echo "::warning::couldn't draft nightly highlights, using GitHub's notes"
        : >"$summary"
    fi
elif [[ -s $summary ]]; then
    reviewed=$summary
    summary=$(mktemp)
    target/debug/xtask release-notes "${previous:-HEAD}" --reviewed "$reviewed" >"$summary"
fi

notes=(--generate-notes ${previous:+--notes-start-tag "$previous"})
if [[ -s $summary ]]; then
    body=$(mktemp)
    {
        cat "$summary"
        printf '\n\n<details>\n<summary>Full changelog</summary>\n\n'
        gh api "repos/$GH_REPO/releases/generate-notes" -f tag_name="$tag" \
            -f target_commitish="$commit" ${previous:+-f previous_tag_name="$previous"} --jq .body
        printf '\n</details>\n'
    } >"$body"
    notes=(--notes-file "$body")
fi
gh release create "$tag" "${create[@]}" --title "piqueld ${tag#v}" "${notes[@]}" \
    target/dist/*.tar.gz target/dist/SHA256SUMS
