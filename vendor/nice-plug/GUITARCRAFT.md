nice-plug 0.4.2 (crates.io, ISC). Changes live in src/wrapper/vst3/inner.rs
and wrapper.rs. Keep the latest IEditController value available to hosts
between setParamNormalized and the corresponding audio parameter flush.
The processor still receives timed changes at the scheduled sample.
This fixes immediate readback during the Steinberg bypass persistence test.
Remove this local copy when the upstream wrapper provides the same behavior.
