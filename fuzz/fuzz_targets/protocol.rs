#![no_main]
//! Whatever can be read as a message must survive being written and read again.

use binc::network_protocol::{NetworkRequest, NetworkResponse};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(request) = NetworkRequest::read(&mut &data[..]) {
        let mut written = vec![];
        request.write(&mut written).unwrap();
        let copy = NetworkRequest::read(&mut written.as_slice()).unwrap();
        assert_eq!(copy.to_string(), request.to_string());
    }

    if let Ok(response) = NetworkResponse::read(&mut &data[..]) {
        let _ = response.as_journal();
        let mut written = vec![];
        response.write(&mut written).unwrap();
        let copy = NetworkResponse::read(&mut written.as_slice()).unwrap();
        assert_eq!(copy.to_string(), response.to_string());
    }
});
