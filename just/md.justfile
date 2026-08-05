set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

fmt:
    rumdl fmt .

fmt-check:
    rumdl fmt --check .
