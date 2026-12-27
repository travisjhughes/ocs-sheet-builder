//! A picture that is kept in the drawing: an OLE frame that holds the file, as
//! the program makes one, so that the drawing needs no other file.

use crate::document::compound_file::{
    BinaryRecord, CompoundEntry, CompoundFile, CompoundStorage, CompoundStream,
    CompoundStreamContent, StructuredStoragePayload,
};
use crate::document::entities::{Ole2Frame, OleFrameEnvelope, OleObjectType};
use crate::document::types::Vector3;

/// The stream with the picture file, after its length in four bytes.
const NATIVE: &str = "\u{1}Ole10Native";
/// The stream with the picture that programs draw which do not know the file.
const PRESENTATION: &str = "\u{2}OlePres000";
/// The kind of a frame with an embedded object, and the 26 bytes that follow
/// its corners in a saved drawing.
const MARKER: u16 = 0x5580;
const HEADER: [u8; 26] = [
    0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0,
];

/// The frame of the PNG or JPEG `file` between two corners.
pub fn frame(file: &[u8], upper_left: Vector3, lower_right: Vector3) -> Result<Ole2Frame, String> {
    let picture = image::load_from_memory(file).map_err(|error| error.to_string())?;
    let mut native = (file.len() as u32).to_le_bytes().to_vec();
    native.extend_from_slice(file);
    let stream = |name: &str, data: &[u8]| {
        CompoundEntry::Stream(CompoundStream {
            name: name.to_string(),
            class_id: [0; 16],
            state_bits: 0,
            creation_time: 0,
            modified_time: 0,
            content: CompoundStreamContent::Binary(BinaryRecord::split(data, 4096)),
        })
    };
    let entries = vec![
        stream(NATIVE, &native),
        stream(PRESENTATION, &presentation(&picture)),
    ];
    let mut frame = Ole2Frame::new();
    frame.ole_object_type = OleObjectType::Embedded;
    frame.source_application = "OpenCADStudio".to_string();
    frame.upper_left_corner = upper_left;
    frame.lower_right_corner = lower_right;
    frame.envelope = OleFrameEnvelope::Geometry {
        marker: MARKER,
        upper_right: Vector3::new(lower_right.x, upper_left.y, upper_left.z),
        lower_left: Vector3::new(upper_left.x, lower_right.y, lower_right.z),
        extension_records: BinaryRecord::split(&HEADER, 4096),
    };
    frame.storage = StructuredStoragePayload {
        leading_records: Vec::new(),
        compound_file: Some(CompoundFile {
            minor_version: 0x003E,
            major_version: 3,
            transaction_signature: 0,
            root: CompoundStorage {
                name: "Root Entry".to_string(),
                class_id: [0; 16],
                state_bits: 0,
                creation_time: 0,
                modified_time: 0,
                entries,
            },
        }),
        trailing_records: Vec::new(),
    };
    Ok(frame)
}

/// `picture` as a bitmap in an OLE presentation (MS-OLEDS 2.3.4), at 96 pixels
/// for an inch. Clear parts are white, as on the paper.
fn presentation(picture: &image::DynamicImage) -> Vec<u8> {
    let picture = picture.to_rgba8();
    let (width, height) = picture.dimensions();
    let stride = (width as usize * 3).div_ceil(4) * 4;
    let size = stride * height as usize;
    let mut bitmap = Vec::with_capacity(40 + size);
    for value in [40, width, height, 1 | 24 << 16, 0, size as u32, 3780, 3780, 0, 0] {
        bitmap.extend_from_slice(&value.to_le_bytes());
    }
    // Rows go up, and a pixel is blue, green, red.
    for row in picture.rows().rev() {
        let start = bitmap.len();
        for pixel in row {
            let [r, g, b, a] = pixel.0.map(u32::from);
            let over = |colour: u32| ((colour * a + 255 * (255 - a)) / 255) as u8;
            bitmap.extend_from_slice(&[over(b), over(g), over(r)]);
        }
        bitmap.resize(start + stride, 0);
    }
    let himetric = |pixels: u32| pixels * 2540 / 96;
    let mut out = Vec::with_capacity(40 + bitmap.len());
    // A device independent bitmap for any device, content aspect, any index.
    let head = [0xFFFF_FFFF, 8, 4, 1, 0xFFFF_FFFF, 0, 0];
    let tail = [himetric(width), himetric(height), bitmap.len() as u32];
    for value in head.into_iter().chain(tail) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend(bitmap);
    out
}
