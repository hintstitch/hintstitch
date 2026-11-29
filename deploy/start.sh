#!/bin/sh
set -eu
umask 077
if [ -z "${HINTSTITCH_MASTER_KEY:-}" ]; then
  if [ ! -e /data/master.key ]; then
    tmp=$(mktemp /data/key.XXXXXX)
    openssl rand -base64 32 > "$tmp"
    ln "$tmp" /data/master.key || test -s /data/master.key
    rm "$tmp"
  fi
  HINTSTITCH_MASTER_KEY=$(cat /data/master.key)
  export HINTSTITCH_MASTER_KEY
fi
exec hintstitch-server /etc/hintstitch.toml "$@"
