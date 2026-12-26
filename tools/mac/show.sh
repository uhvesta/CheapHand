#!/usr/bin/env bash
# Prints the pictures into the log, from where they can be taken without an artifact.
for f in pictures/*.png; do
  sips -s format jpeg -s formatOptions 55 --resampleWidth 1100 "$f" --out "$f.jpg" >/dev/null
  echo "::group::$f"; base64 -b 60000 -i "$f.jpg" | sed "s|^|PICTURE $(basename "$f") |"; echo "::endgroup::"
done
