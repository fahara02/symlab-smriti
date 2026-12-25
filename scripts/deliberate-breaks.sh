#!/bin/sh
# Breaks the places and the drill once on purpose, each in a throwaway copy of the workspace,
# and runs the attack test that must catch it. The real sources are never changed. Starts the
# same local MinIO server as scripts/s3-test.sh for the S3 breaks.
# Usage (from the workspace root, inside a Linux container): sh scripts/deliberate-breaks.sh
set -u
work=$(mktemp -d)
server=
trap 'kill "$server" 2>/dev/null || true; rm -rf "$work"' EXIT
release=RELEASE.2026-12-16T00-00-00Z
tarball=silo_20261216000000.0.0_linux_amd64.tar.gz
sum=48145b42e519e1e0e60335e84780b490597825ca72c9ba324dc8e90cacbf61e5
curl -fsSL -o "$work/server.tar.gz" "https://github.com/pgsty/silo/releases/download/$release/$tarball"
echo "$sum  $work/server.tar.gz" | sha256sum -c - >/dev/null || exit 1
mkdir -p "$work/unpacked" "$work/data"
tar -xzf "$work/server.tar.gz" -C "$work/unpacked" && rm -f "$work/server.tar.gz"
mv "$(find "$work/unpacked" -type f \( -name minio -o -name silo \) | head -1)" "$work/minio"
MINIO_ROOT_USER=smriti-test MINIO_ROOT_PASSWORD=invented-secret-0123 \
  "$work/minio" server "$work/data" --address 127.0.0.1:9123 --quiet >"$work/log" 2>&1 &
server=$!
sleep 4
export SMRITI_S3_ENDPOINT=http://127.0.0.1:9123 SMRITI_S3_ACCESS=smriti-test
export SMRITI_S3_SECRET=invented-secret-0123 CARGO_TARGET_DIR=$PWD/target-breaks
root=$PWD

# break <name> <file> <from> <to> <package> <test file> [filter]
breaks() {
  name=$1; file=$2; from=$3; to=$4; package=$5; test=$6; filter=${7:-}
  case "$name" in ${ONLY:-*}) ;; *) return ;; esac
  rm -rf "$work/copy" && mkdir "$work/copy"
  (cd "$root" && tar --exclude=./target --exclude=./target-breaks --exclude=./.git -cf - .) | tar -xf - -C "$work/copy"
  grep -qF "$from" "$work/copy/$file" || { echo "BREAK $name: pattern not found"; return; }
  F="$from" T="$to" perl -0pi -e 's/\Q$ENV{F}\E/$ENV{T}/' "$work/copy/$file"
  target="--test $test"; [ "$test" = lib ] && target=--lib
  if (cd "$work/copy" && cargo test -p "$package" $target $filter >"$work/out" 2>&1); then
    echo "BREAK $name: NOT CAUGHT"
  else
    echo "BREAK $name: caught by $test: $(grep -E '^test .* FAILED$' "$work/out" | sed 's/^test //; s/ \.\.\. FAILED//' | tr '\n' ' ')"
  fi
}

breaks s3-no-conditional-create crates/smriti-store/src/s3/put.rs \
  'headers: vec![("if-none-match".to_owned(), "*".to_owned())],' 'headers: vec![],' \
  smriti-store s3_contract
breaks s3-delete-without-version crates/smriti-store/src/s3/lock.rs \
  'let deleted = delete_version(place, key, version.as_deref());' \
  'let deleted = delete_version(place, key, None);' smriti-store s3_contract
breaks s3-store-order crates/smriti-store/src/s3/list.rs \
  'entries.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));' 'let _unsorted = ();' \
  smriti-store s3_contract
breaks seal-key-on-place crates/smriti-store/src/seal/key.rs \
  'if key.starts_with(&root) {' 'if key.starts_with(&root) && false {' smriti-store sealed_contract
breaks seal-no-last-flag crates/smriti-store/src/seal/stream.rs \
  'let flag = [u8::from(last)];' 'let flag = [u8::from(last && false)];' smriti-store lib
breaks seal-exists-compares-sealed-bytes crates/smriti-store/src/seal/mod.rs \
  'Err(PlaceError::Exists { key, .. }) => {
                let (_size, existing) = self.plain_digest(&key)?;' \
  'Err(PlaceError::Exists { key, same_bytes }) => {
                let existing = if same_bytes { offered.1 } else { [0; 32] };' smriti-store sealed_contract
breaks external-trusts-any-header crates/smriti-store/src/external/mod.rs \
  'Some(hex) => verdict(hex == to_hex(expected), CheckedBy::DigestHeader),' \
  'Some(_hex) => verdict(true, CheckedBy::DigestHeader),' smriti-store external_place
breaks external-writes-through crates/smriti-store/src/external/mod.rs \
  'fn hold(&self, _key: &Key, _duration: Duration) -> Result<HoldTicket, PlaceError> {
        Err(READ_ONLY)' \
  'fn hold(&self, key: &Key, _duration: Duration) -> Result<HoldTicket, PlaceError> {
        let _sent = self.send("PUT", &self.object_url(key));
        Err(READ_ONLY)' smriti-store external_place
breaks drill-trusts-verdicts crates/smriti-engine/src/drill/record.rs \
  'if expected != record.verdicts {' 'if expected != record.verdicts && false {' smriti-engine drill
breaks drill-sample-ignores-seed crates/smriti-engine/src/drill/sample.rs \
  'let _new = lowest.insert((score(*seed, &object), object), ());' \
  'let _new = lowest.insert((object.0, object), ());' smriti-engine lib
breaks drill-proves-with-damage crates/smriti-engine/src/drill/mod.rs \
  '(Ok((size, _other)), Ok(())) => (Outcome::Damaged, size),' \
  '(Ok((size, _other)), Ok(())) => (Outcome::Restored, size),' smriti-engine drill
