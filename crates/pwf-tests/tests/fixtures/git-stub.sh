#!/bin/sh
# Answers the worktree queries pwf makes; GIT_STUB_TOPLEVEL names the project checkout,
# GIT_STUB_ADD_FAILS makes `worktree add` fail, GIT_STUB_FOREIGN_DIRECTORY belongs to another
# repository, and GIT_STUB_BRANCH is the branch an existing worktree is on.
case "$3 $4" in
  "rev-parse --show-toplevel") printf '%s\n' "${GIT_STUB_TOPLEVEL:?GIT_STUB_TOPLEVEL is required}" ;;
  "rev-parse --path-format=absolute")
    if [ "$5" = --git-path ]; then
      printf '%s\n' /shared/repository/.git/worktrees/stub/locked
    elif [ "$2" = "${GIT_STUB_FOREIGN_DIRECTORY:-}" ]; then
      printf '%s\n' /foreign/repository/.git
    else
      printf '%s\n' /shared/repository/.git
    fi ;;
  "show-ref --verify") exit 1 ;;
  "symbolic-ref --quiet") printf '%s\n' "${GIT_STUB_BRANCH:-foo1}" ;;
  "worktree add")
    if [ -n "${GIT_STUB_ADD_FAILS:-}" ]; then
      echo 'fatal: stub cannot add a worktree' >&2
      exit 128
    fi
    mkdir -p "$7" ;;
esac
