#!/bin/sh
# nextest setup script (see .config/nextest.toml): starts the PostgreSQL server
# shared by all tests of one run and removes it when nextest exits.
set -eu

# Keep in sync with `POSTGRES_TAG` in tests/common/mod.rs.
image=postgres:16-alpine
name="stec-shopster-test-$$-$(date +%s)"
nextest_pid=$PPID

# nextest has no teardown scripts, so a watcher outlives this script. It is
# started before the container, so an interrupted run is cleaned up too.
(
    trap '' HUP INT TERM
    while kill -0 "$nextest_pid" 2>/dev/null; do sleep 1; done
    docker rm --force --volumes "$name"
) </dev/null >/dev/null 2>&1 &

# The data directory is a tmpfs, so no volume is ever created.
docker run --detach --rm --name "$name" \
    --tmpfs /var/lib/postgresql/data \
    --env POSTGRES_PASSWORD=postgres \
    --publish 127.0.0.1::5432 \
    "$image" -c max_connections=500 -c fsync=off >/dev/null

# Over TCP: the temporary server of the initialisation only listens on a socket.
attempts=0
until docker exec "$name" pg_isready --quiet --host 127.0.0.1 --username postgres; do
    attempts=$((attempts + 1))
    if [ "$attempts" -ge 300 ]; then
        docker logs "$name" >&2
        echo "PostgreSQL did not become ready" >&2
        exit 1
    fi
    sleep 0.2
done

address=$(docker port "$name" 5432/tcp)
echo "SHOPSTER_TEST_POSTGRES_URL=postgres://postgres:postgres@$address" >>"$NEXTEST_ENV"
