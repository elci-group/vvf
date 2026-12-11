#!/bin/bash
# Stand-in for ffplay in `vvf play --player`: ignores its arguments, takes
# nothing for SLOW_PLAYER_DELAY seconds (so the play buffer fills to its
# envelope), then hashes everything it is fed into SLOW_PLAYER_OUT.
sleep "${SLOW_PLAYER_DELAY:-20}"
sha256sum | cut -c1-16 > "${SLOW_PLAYER_OUT:-/dev/stdout}"
