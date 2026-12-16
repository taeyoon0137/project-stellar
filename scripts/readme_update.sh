#!/bin/bash

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

README_NAMES=(README README.ko)
PRESET_HERO_FILE="$ROOT_DIR/assets/docs/readme-hero.preset.svg"
HERO_FILE="$ROOT_DIR/assets/docs/readme-hero.svg"

for name in "${README_NAMES[@]}"; do
  if [ ! -f "$ROOT_DIR/assets/docs/$name.preset.md" ]; then
    echo "Error: missing assets/docs/$name.preset.md" >&2
    exit 1
  fi
done

if [ ! -f "$PRESET_HERO_FILE" ]; then
  echo "Error: readme-hero.preset.svg file not found at $PRESET_HERO_FILE"
  exit 1
fi

# Fallback text drawn behind the hero images.
PROJECT_NAME="Project Stellar"

# Prefer the configured Git remote, then fall back to the canonical project URL.
REPOSITORY_URL="$(git -C "$ROOT_DIR" config --get remote.origin.url || true)"
if [ -z "$REPOSITORY_URL" ]; then
  REPOSITORY_URL="https://github.com/taeyoon0137/project-stellar"
fi

REPOSITORY_URL="${REPOSITORY_URL#git+}"
REPOSITORY_URL="${REPOSITORY_URL%.git}"
REPOSITORY_URL="${REPOSITORY_URL/git@github.com:/https:\/\/github.com\/}"

# Generate assets/docs/readme-hero.svg:
# - replace the fallback text with the project name
# - embed any existing hero images as base64 data URIs
# - drop <image> tags for hero images that do not exist
perl -MMIME::Base64=encode_base64 -0pe '
  BEGIN {
    ($root_dir, $project_name) = @ARGV;
    @ARGV = @ARGV[2..$#ARGV];

    %mime_by_ext = (
      jpg => "image/jpeg",
      jpeg => "image/jpeg",
      png => "image/png",
    );
  }

  sub escape_xml {
    my ($text) = @_;
    $text =~ s/&/&amp;/g;
    $text =~ s/</&lt;/g;
    $text =~ s/>/&gt;/g;
    return $text;
  }

  sub embed_image {
    my ($tag, $file_name) = @_;
    my $path = "$root_dir/assets/docs/$file_name";
    return "" unless -f $path;

    my ($ext) = $file_name =~ /\.([^.]+)$/;
    $ext = lc($ext // "");
    my $mime = $mime_by_ext{$ext};
    return "" unless $mime;

    open my $image, "<:raw", $path or die "Error: failed to read $path: $!";
    local $/;
    my $bytes = <$image>;
    close $image;

    my $data_uri = "data:$mime;base64," . encode_base64($bytes, "");
    $tag =~ s|href="\./\Q$file_name\E"|href="$data_uri"|;
    return $tag;
  }

  s|(<text class="r"[^>]*>)(.*?)(</text>)|$1 . escape_xml($project_name) . $3|e;
  s|<image\b(?=[^>]*\bhref="\./([^"]+)")[^>]*/>|embed_image($&, $1)|ge;
' "$ROOT_DIR" "$PROJECT_NAME" "$PRESET_HERO_FILE" > "$HERO_FILE"

# Generate the English and Korean READMEs:
# - substitute the repository URL
# - rewrite ../../<path> source paths (relative to assets/docs/) to ./<path> for the root-level README
for name in "${README_NAMES[@]}"; do
  perl -0pe '
    BEGIN {
      ($repository_url) = @ARGV;
      @ARGV = @ARGV[1..$#ARGV];
    }

    s/\$\{repositoryUrl\}/$repository_url/g;
    s|\.\./\.\./|./|g;
  ' "$REPOSITORY_URL" "$ROOT_DIR/assets/docs/$name.preset.md" > "$ROOT_DIR/$name.md"
done

echo "README.md, README.ko.md and readme-hero.svg updated successfully"
