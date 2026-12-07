#!/usr/bin/env bash
# Start the test servers (S-72): Postgres with TLS and an S3-compatible store.
# Usage: servers.sh up | down | env
#   up    remove old containers, start new ones, load the test data
#   down  remove the containers
#   env   print the variables the server tests read, as `export` lines
set -Eeuo pipefail

pw=vdrs-test
pg_port=55432
s3_port=59000
visidata=${VDRS_VISIDATA:?set VDRS_VISIDATA to the VisiData checkout (just setup)}
python=${VDRS_PYTHON:-python3}

die() {
  echo "servers.sh: $*" >&2
  exit 1
}

need_docker() {
  command -v docker >/dev/null || die "docker is not installed"
  docker info >/dev/null 2>&1 ||
    die "docker is not running, or this user can't use it (docker group)"
}

down() {
  docker rm -f vdrs-pg vdrs-s3 >/dev/null 2>&1 || true
}

wait_for() {
  local what=$1
  shift
  for _ in $(seq 60); do
    if "$@" >/dev/null 2>&1; then
      return 0
    fi
    sleep 1
  done
  die "$what didn't start in 60 s"
}

up() {
  # under sudo, $HOME (and so the default checkout path) is root's
  [ -f "$visidata/dev/setup-postgres.sh" ] ||
    die "no VisiData checkout at $visidata (just setup; don't run under sudo)"
  need_docker
  down
  docker run -d --name vdrs-pg -p "$pg_port:5432" -e POSTGRES_PASSWORD=$pw \
    -v "$visidata:/vd:ro" postgres:17 \
    -c ssl=on \
    -c ssl_cert_file=/etc/ssl/certs/ssl-cert-snakeoil.pem \
    -c ssl_key_file=/etc/ssl/private/ssl-cert-snakeoil.key >/dev/null
  docker run -d --name vdrs-s3 -p "$s3_port:9000" \
    -e RUSTFS_ACCESS_KEY=vdrs -e RUSTFS_SECRET_KEY=$pw rustfs/rustfs >/dev/null

  # The image runs a setup server first, then restarts as the real one.
  wait_for postgres sh -c 'docker logs vdrs-pg 2>&1 | grep -q "init process complete"'
  wait_for postgres docker exec vdrs-pg pg_isready -q
  # VisiData's own script makes its `vdtest` database
  docker exec -w /vd -e PGUSER=postgres vdrs-pg bash dev/setup-postgres.sh >/dev/null

  wait_for s3 curl -s -o /dev/null "http://localhost:$s3_port/"
  local data
  data=$(mktemp -d)
  trap 'rm -rf "$data"' RETURN
  printf 'a,b\n1,x\n2,y\n' >"$data/a.csv"
  "$python" -c "import polars as pl, sys; pl.DataFrame({'n': [1, 2, 3]}).write_parquet(sys.argv[1])" \
    "$data/p.parquet"
  local aws=(docker run --rm --network host -v "$data:/f:ro"
    -e AWS_ACCESS_KEY_ID=vdrs -e "AWS_SECRET_ACCESS_KEY=$pw" -e AWS_DEFAULT_REGION=us-east-1
    amazon/aws-cli --endpoint-url "http://localhost:$s3_port")
  "${aws[@]}" s3 mb s3://vdrs >/dev/null
  "${aws[@]}" s3 cp /f/a.csv s3://vdrs/t/a.csv >/dev/null
  "${aws[@]}" s3 cp /f/p.parquet s3://vdrs/t/p.parquet >/dev/null
}

env_lines() {
  cat <<EOF
export VDRS_PG_URL=postgres://postgres:$pw@localhost:$pg_port/postgres
export VDRS_S3_ENDPOINT=http://localhost:$s3_port
export VDRS_S3_URL=s3://vdrs/t/
export AWS_ACCESS_KEY_ID=vdrs
export AWS_SECRET_ACCESS_KEY=$pw
EOF
}

case ${1:-} in
  up) up ;;
  down) down ;;
  env) env_lines ;;
  *) die "usage: servers.sh up | down | env" ;;
esac
