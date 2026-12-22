// Check raw element names before lossy deserialization can hide extensions.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
use quick_xml::{Reader, events::Event};

fn children(parent: &[u8]) -> &'static str {
    match parent {
        b"" => "KeePassFile",
        b"KeePassFile" => "Meta Root",
        b"Root" => "Group DeletedObjects",
        b"Meta" => {
            "Generator SettingsChanged DatabaseName DatabaseNameChanged DatabaseDescription DatabaseDescriptionChanged DefaultUserName DefaultUserNameChanged MaintenanceHistoryDays Color MasterKeyChanged MasterKeyChangeRec MasterKeyChangeForce MemoryProtection CustomIcons RecycleBinEnabled RecycleBinUUID RecycleBinChanged EntryTemplatesGroup EntryTemplatesGroupChanged HistoryMaxItems HistoryMaxSize LastSelectedGroup LastTopVisibleGroup CustomData"
        }
        b"MemoryProtection" => {
            "ProtectTitle ProtectUserName ProtectPassword ProtectURL ProtectNotes"
        }
        b"CustomIcons" => "Icon",
        b"Icon" => "UUID Data Name LastModificationTime",
        b"CustomData" => "Item",
        b"Item" => "Key Value LastModificationTime",
        b"DeletedObjects" => "DeletedObject",
        b"DeletedObject" => "UUID DeletionTime",
        b"Group" => {
            "UUID Name Notes IconID CustomIconUUID Times IsExpanded DefaultAutoTypeSequence EnableAutoType EnableSearching LastTopVisibleEntry Tags PreviousParentGroup CustomData Group Entry"
        }
        b"Entry" => {
            "UUID IconID CustomIconUUID ForegroundColor BackgroundColor OverrideURL Tags Times String Binary AutoType History CustomData QualityCheck PreviousParentGroup"
        }
        b"Times" => {
            "CreationTime LastModificationTime LastAccessTime ExpiryTime Expires UsageCount LocationChanged"
        }
        b"String" | b"Binary" => "Key Value",
        b"AutoType" => "Enabled DataTransferObfuscation DefaultSequence Association",
        b"Association" => "Window KeystrokeSequence",
        b"History" => "Entry",
        _ => "",
    }
}

pub fn recognized(xml: &[u8]) -> Result<bool> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::<Vec<u8>>::new();
    loop {
        match reader.read_event()? {
            Event::Start(node) => {
                let parent = stack.last().map(Vec::as_slice).unwrap_or_default();
                if !children(parent)
                    .split_ascii_whitespace()
                    .any(|tag| tag.as_bytes() == node.name().as_ref().as_bytes())
                {
                    return Ok(false);
                }
                for attr in node.attributes() {
                    let key = attr?.key;
                    if node.name().as_ref().as_bytes() != b"Value"
                        || !matches!(
                            (parent, key.as_ref().as_bytes()),
                            (b"String", b"Protected") | (b"Binary", b"Ref")
                        )
                    {
                        return Ok(false);
                    }
                }
                stack.push(node.name().as_ref().as_bytes().to_vec());
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::DocType(_) | Event::PI(_) => return Ok(false),
            Event::Eof => return Ok(stack.is_empty()),
            _ => {}
        }
    }
}

#[test]
fn unknown_nodes_and_attributes_are_not_silently_discarded() {
    assert!(recognized(b"<KeePassFile><Meta/></KeePassFile>").unwrap());
    assert!(!recognized(b"<KeePassFile><Meta><Extension/></Meta></KeePassFile>").unwrap());
    assert!(!recognized(b"<KeePassFile><Meta x='1'/></KeePassFile>").unwrap());
    assert!(!recognized(b"<KeePassFile><Meta><Entry/></Meta></KeePassFile>").unwrap());
}
