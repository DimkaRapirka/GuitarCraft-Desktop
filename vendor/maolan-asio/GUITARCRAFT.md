GuitarCraft uses maolan-asio 0.0.1 (crates.io, BSD-2-Clause, see LICENSE).
The local copy keeps the callback table alive until disposeBuffers, restores
the ASIOTimeInfo sampleRate field, uses atomics for asynchronous notifications
and accepts little-endian 24-bit samples in 32-bit containers. The fake driver
keeps a pointer to the callback table to exercise the driver lifetime contract.
Run cargo test -p maolan-asio to test without hardware.
