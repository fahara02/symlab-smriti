//! What talking to a remote store needs: a small HTTP/1.1 client, AWS SigV4 signing, a wall
//! clock for dates, and a little XML.

pub mod base64;
pub mod body;
pub mod http;
pub mod sigv4;
pub mod wall;
pub mod xml;
