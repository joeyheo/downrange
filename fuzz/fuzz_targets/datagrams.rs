#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| downranged::fuzzing::datagrams(data));
