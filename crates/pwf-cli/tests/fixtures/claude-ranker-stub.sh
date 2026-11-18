#!/bin/sh
# Records the ranking request and answers from a neighboring .answer file, or fails without it.
cat > "${RANKER_STUB_LOG:?RANKER_STUB_LOG is required}"
printf '%s\n' "$*" >> "$RANKER_STUB_LOG"
[ -f "$RANKER_STUB_LOG.answer" ] || exit 1
cat "$RANKER_STUB_LOG.answer"
