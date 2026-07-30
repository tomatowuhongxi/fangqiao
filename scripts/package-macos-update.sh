#!/bin/zsh

set -euo pipefail

script_dir="${0:A:h}"
project_root="${script_dir:h}"
bundle_dir="$project_root/src-tauri/target/release/bundle/macos"
app_path="$bundle_dir/方桥.app"
archive_path="$bundle_dir/方桥.app.tar.gz"
private_key="$project_root/work/updater/fangqiao-updater.key"

if [[ ! -d "$app_path" ]]; then
  print -u2 "找不到 $app_path，请先完成 Tauri release 构建。"
  exit 1
fi

if [[ ! -f "$private_key" ]]; then
  print -u2 "找不到更新签名私钥：$private_key"
  exit 1
fi

/usr/bin/codesign --force --deep --sign - "$app_path"
/usr/bin/codesign --verify --deep --strict --verbose=2 "$app_path"

(
  cd "$bundle_dir"
  COPYFILE_DISABLE=1 tar -czf "${archive_path:t}" "${app_path:t}"
)

cd "$project_root"
npm run tauri -- signer sign \
  -f "$private_key" \
  -p "" \
  "$archive_path"

print "macOS 更新包和签名已准备完成："
print -- "- $archive_path"
print -- "- $archive_path.sig"
