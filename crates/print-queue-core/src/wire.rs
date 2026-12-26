//! One IPP request and its answer.

use std::io::Cursor;

use ipp::attribute::{IppAttribute, IppAttributeGroup};
use ipp::model::{DelimiterTag, IppVersion, Operation};
use ipp::parser::IppParser;
use ipp::reader::IppReader;
use ipp::request::IppRequestResponse;
use ipp::value::IppValue;

use crate::error::Error;
use crate::transport::{MAX_BODY, Server};

/// Operation codes beyond the ones in [`crate::op`].
pub(crate) mod code {
    pub const PRINT_JOB: u16 = 0x0002;
    pub const GET_JOB_ATTRIBUTES: u16 = 0x0009;
    pub const GET_JOBS: u16 = 0x000A;
    pub const GET_PRINTER_ATTRIBUTES: u16 = 0x000B;
    pub const CUPS_GET_PRINTERS: u16 = 0x4002;
    pub const CUPS_GET_DOCUMENT: u16 = 0x4027;
    pub const CREATE_PRINTER_SUBSCRIPTIONS: u16 = 0x0016;
    pub const RENEW_SUBSCRIPTION: u16 = 0x001A;
    pub const CANCEL_SUBSCRIPTION: u16 = 0x001B;
}

pub(crate) struct Request(IppRequestResponse, u64);

fn name(value: &str) -> Result<ipp::value::IppName, Error> {
    value
        .try_into()
        .map_err(|_| Error::Protocol("name too long"))
}

pub(crate) fn keyword(value: &str) -> Result<IppValue, Error> {
    value
        .try_into()
        .map(IppValue::Keyword)
        .map_err(|_| Error::Protocol("keyword too long"))
}

pub(crate) fn name_value(value: &str) -> Result<IppValue, Error> {
    name(value).map(IppValue::NameWithoutLanguage)
}

pub(crate) fn mime(value: &str) -> Result<IppValue, Error> {
    value
        .try_into()
        .map(IppValue::MimeMediaType)
        .map_err(|_| Error::Protocol("type too long"))
}

pub(crate) fn uri(value: &str) -> Result<IppValue, Error> {
    value
        .try_into()
        .map(IppValue::Uri)
        .map_err(|_| Error::Protocol("address too long"))
}

impl Request {
    pub fn new(operation: u16) -> Result<Request, Error> {
        let mut message = IppRequestResponse::new(IppVersion::v2_0(), Operation::GetJobs, None)
            .map_err(|_| Error::Protocol("request"))?;
        message.header_mut().operation_or_status = operation as i16;
        Ok(Request(message, MAX_BODY))
    }

    /// Adds an operation attribute. CUPS wants the target (printer and job) first.
    pub fn attribute(&mut self, attribute: &str, value: IppValue) -> Result<(), Error> {
        self.add(DelimiterTag::OperationAttributes, attribute, value)
    }

    pub fn add(
        &mut self,
        tag: DelimiterTag,
        attribute: &str,
        value: IppValue,
    ) -> Result<(), Error> {
        self.0
            .attributes_mut()
            .add(tag, IppAttribute::new(name(attribute)?, value));
        Ok(())
    }

    pub fn user(&mut self, user: &str) -> Result<(), Error> {
        self.attribute(
            "requesting-user-name",
            IppValue::NameWithoutLanguage(name(user)?),
        )
    }

    pub fn requested(&mut self, attributes: &[&str]) -> Result<(), Error> {
        let values = attributes
            .iter()
            .map(|a| keyword(a))
            .collect::<Result<Vec<_>, _>>()?;
        self.attribute("requested-attributes", IppValue::Array(values))
    }

    /// Lets the answer be up to `max` bytes.
    pub fn limit(&mut self, max: u64) {
        self.1 = max;
    }

    /// Sends the request with `document` after it, which is empty for most.
    pub fn send(
        self,
        server: &Server,
        path: &str,
        peer_user: Option<&str>,
        document: &[u8],
    ) -> Result<Answer, Error> {
        let mut message = self.bytes();
        message.extend_from_slice(document);
        let (status, body) = server
            .post(path, peer_user, &message, self.1)
            .map_err(Error::Unreachable)?;
        match status {
            200 => Answer::read(body),
            401 | 403 => Err(Error::NotAllowed),
            _ => Err(Error::Protocol("unexpected HTTP status")),
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.0.to_bytes().to_vec()
    }
}

/// Collections inside collections that an answer may hold. Printers use a few.
const DEEPEST: usize = 50;
const BEGIN_COLLECTION: u8 = 0x34;
const END_COLLECTION: u8 = 0x37;
const END_OF_ATTRIBUTES: u8 = 0x03;

/// Whether the attributes of an IPP message nest deeper than [`DEEPEST`]. The parser copies a
/// collection by calling itself once a level, which ends the program when the stack is full.
/// What is cut off or malformed is left to the parser.
fn nested_too_deep(body: &[u8]) -> bool {
    // After the version, status and request number.
    let mut rest = body.get(8..).unwrap_or_default();
    let mut depth = 0_usize;
    while let Some((&tag, after)) = rest.split_first() {
        rest = after;
        match tag {
            END_OF_ATTRIBUTES => break,
            // The start of a group.
            ..0x10 => continue,
            BEGIN_COLLECTION => depth += 1,
            END_COLLECTION => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth > DEEPEST {
            return true;
        }
        // A name and a value, each after its length.
        for _ in 0..2 {
            let Some((length, after)) = rest.split_first_chunk() else {
                return false;
            };
            let length = usize::from(u16::from_be_bytes(*length));
            let Some(after) = after.get(length..) else {
                return false;
            };
            rest = after;
        }
    }
    false
}

pub(crate) struct Answer(IppRequestResponse);

impl Answer {
    /// Reads an IPP message, and turns a failure it reports into an error.
    pub fn read(body: Vec<u8>) -> Result<Answer, Error> {
        if nested_too_deep(&body) {
            return Err(Error::Protocol("IPP message nested too deep"));
        }
        let message = IppParser::new(IppReader::new(Cursor::new(body)))
            .parse()
            .map_err(|_| Error::Protocol("bad IPP message"))?;
        let status = message.header().operation_or_status as u16;
        match status {
            0x0000..=0x00FF => Ok(Answer(message)),
            0x0401..=0x0403 => Err(Error::NotAllowed),
            0x0404 => Err(Error::NotPossible),
            0x0406 | 0x0407 => Err(Error::NotFound),
            other => Err(Error::Status(other)),
        }
    }

    /// What follows the attributes: a document, when one was asked for.
    pub fn into_data(self) -> Result<Vec<u8>, Error> {
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut self.0.into_payload(), &mut data)
            .map_err(|_| Error::Protocol("document"))?;
        Ok(data)
    }

    pub fn groups(&self, tag: DelimiterTag) -> impl Iterator<Item = &IppAttributeGroup> {
        self.0.attributes().groups_of(tag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An answer whose one attribute holds `levels` collections, each inside the one before.
    fn nested(levels: usize) -> Vec<u8> {
        // successful-ok, request 1, and the printer's attributes.
        let mut message = vec![2, 0, 0, 0, 0, 0, 0, 1, 4];
        message.extend([0x34, 0, 1, b'a', 0, 0]);
        for _ in 1..levels {
            // A member named "m" whose value is the next collection.
            message.extend([0x4a, 0, 0, 0, 1, b'm', 0x34, 0, 0, 0, 0]);
        }
        for _ in 0..levels {
            message.extend([0x37, 0, 0, 0, 0]);
        }
        message.push(3);
        message
    }

    /// Reads on a thread with the stack that a thread of the app has.
    fn read_on_a_small_stack(body: Vec<u8>) -> Result<(), String> {
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || Answer::read(body).map(drop).map_err(|e| e.to_string()))
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn collections_inside_collections_are_read_fifty_deep_and_no_further() {
        assert_eq!(read_on_a_small_stack(nested(50)), Ok(()));
        assert!(read_on_a_small_stack(nested(51)).is_err());
    }

    #[test]
    fn an_answer_nested_without_end_is_refused_before_it_is_parsed() {
        // 16 bytes a level: about 65 KB and 90 KB, and far more than a thread's stack holds.
        for levels in [4_089, 5_627, 100_000] {
            assert!(read_on_a_small_stack(nested(levels)).is_err(), "{levels}");
        }
    }

    #[test]
    fn what_follows_the_attributes_is_not_looked_into() {
        let mut body = nested(2);
        body.extend([0x34; 500]);
        assert_eq!(read_on_a_small_stack(body), Ok(()));
    }
}
