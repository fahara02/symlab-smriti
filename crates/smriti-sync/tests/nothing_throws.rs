//! Random and damaged bytes given to the frame decoder, and random frames given to every state
//! machine, give typed errors or nothing; never a panic.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    missing_docs,
    unused_results,
    clippy::too_many_lines,
    clippy::let_underscore_must_use,
    clippy::cognitive_complexity,
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::print_stdout,
    clippy::float_arithmetic
)]

mod support;

use smriti_core::ObjectId;
use smriti_sync::*;
use support::*;

fn random_frame(rng: &mut Rng) -> Frame {
    let object = ObjectId([rng.next() as u8; 32]);
    let part = Part {
        bits: (rng.next() % 4) as u8,
        value: (rng.next() % 4) as u32,
    };
    match rng.below(7) {
        0 => Frame::Want(Want {
            session: rng.next(),
            part,
            range: Range {
                start: rng.next(),
                count: rng.next() as u32,
            },
        }),
        1 => Frame::Symbols(Symbols {
            session: rng.next() % 3,
            part,
            snapshot: [rng.next() as u8; 32],
            start: rng.next() % 64,
            cells: vec![
                Cell {
                    sum: [rng.next() as u8; 40],
                    check: rng.next(),
                    count: rng.next() as i64
                };
                (rng.next() % 3) as usize
            ],
        }),
        2 => Frame::Open {
            request: rng.next(),
            object,
        },
        3 => Frame::Header(Header {
            request: rng.next(),
            object,
            size: rng.next() % 100_000,
            piece_size: 1 << (rng.next() % 20),
            root: [1; 32],
        }),
        4 => Frame::NoSuch {
            request: rng.next(),
            object,
        },
        5 => Frame::Ask(Ask {
            request: rng.next(),
            object,
            first: rng.next() as u32,
            count: rng.next() as u32,
        }),
        _ => Frame::Piece(Piece {
            request: rng.next(),
            object,
            index: (rng.next() % 8) as u32,
            bytes: vec![7; (rng.next() % 300) as usize],
            proof: vec![[2; 32]; (rng.next() % 4) as usize],
        }),
    }
}

// covers: REQ-SYNC-013
#[test]
fn random_and_damaged_bytes_give_typed_errors_from_the_decoder() {
    let mut rng = Rng(42);
    for _ in 0..20_000 {
        let length = rng.below(200) as usize;
        let bytes: Vec<u8> = (0..length).map(|_| rng.next() as u8).collect();
        let _ = decode(&bytes);
        let frame = random_frame(&mut rng);
        let mut encoded = encode(&frame);
        if let Ok(back) = decode(&encoded) {
            assert_eq!(back, frame);
        }
        let cut = rng.below(encoded.len() as u64) as usize;
        assert!(decode(&encoded[..cut]).is_err());
        // A hostile peer tags whatever it likes: cut and random bodies with a valid tag.
        let body = &encoded[..encoded.len() - 8];
        let _ = decode(&seal(&body[..rng.below(body.len() as u64) as usize]));
        let _ = decode(&seal(&bytes));
        let mut kind = bytes.clone();
        if let Some(first) = kind.first_mut() {
            *first = 1 + (*first % 7);
        }
        let _ = decode(&seal(&kind));
        let at = rng.below(encoded.len() as u64) as usize;
        encoded[at] ^= 1 << (rng.next() % 8);
        assert!(decode(&encoded).is_err());
    }
}

// covers: REQ-SYNC-013
#[test]
fn random_frames_never_make_a_state_machine_panic() {
    let mut rng = Rng(7);
    let (a, b) = engines(
        9,
        Overlap {
            common: 100,
            only_a: 5,
            size_max: 3_000,
            common_size: 10,
            ..Overlap::default()
        },
    );
    let mut asker = Asker::new(CompareConfig::default(), 1);
    let mut teller = Teller::default();
    let mut server = Server::new({
        let mut value = TransferConfig::default();
        value.piece_min = 1024;
        value
    });
    let mut puller = Puller::new(*a.objects.keys().next().unwrap(), TransferConfig::default());
    let mut requests = 0;
    for now in 0..5_000 {
        let frame = random_frame(&mut rng);
        if let Frame::Want(want) = &frame {
            let want = Want {
                range: Range {
                    start: want.range.start % 1_000,
                    count: want.range.count % 300,
                },
                ..*want
            };
            teller.answer(&want, &a, 4096);
        }
        if let Frame::Symbols(symbols) = &frame {
            asker.on_symbols(symbols);
        }
        server.on_frame(&frame, &a);
        puller.on_frame(&frame);
        asker.poll(now, &b);
        puller.poll(now, &mut requests);
    }
}
