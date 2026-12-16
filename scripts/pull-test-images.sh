#!/usr/bin/env bash
# For CI. Fetches each Docker Hub image named on the command line from Google's copy of Docker Hub
# (mirror.gcr.io, which needs no login) and gives it its Docker Hub name:
#
#   scripts/pull-test-images.sh postgres:17-alpine mysql:8.4
#
# Testcontainers starts a container from an image already on the machine and downloads only a
# missing one, so the tests and the build scripts then never ask Docker Hub. Docker Hub limits how
# often GitHub's runners may pull, and on 2026-12-16 it turned them away altogether
# (https://github.com/actions/runner-images/issues/15549). Java's and Python's Testcontainers can be
# told to use the copy (TESTCONTAINERS_HUB_IMAGE_NAME_PREFIX); Rust's has no such setting.
#
# An image the copy can't serve is left alone, with a warning, and the tests download it from Docker
# Hub as before. So is an image the tests use that the workflow doesn't name here.
set -uo pipefail

for image in "$@"; do
  if docker pull --quiet "mirror.gcr.io/$image" >/dev/null && docker tag "mirror.gcr.io/$image" "$image"; then
    echo "$image: from mirror.gcr.io"
  else
    echo "::warning::$image: not from mirror.gcr.io; the tests will download it from Docker Hub"
  fi
done
