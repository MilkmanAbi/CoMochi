/// Control kinds, shared by every backend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Role {
    Window,
    Dialog,
    Pane,
    Group,
    Custom,
    Button,
    SplitButton,
    Edit,
    Check,
    Radio,
    Combo,
    List,
    Item,
    Tabs,
    Tab,
    MenuBar,
    Menu,
    MenuItem,
    Tree,
    Node,
    Table,
    Row,
    Cell,
    Header,
    Link,
    Text,
    Image,
    Slider,
    Spinner,
    Progress,
    StatusBar,
    ToolBar,
    TitleBar,
    ScrollBar,
    Separator,
    Thumb,
    Document,
    Tooltip,
    Calendar,
    #[default]
    Unknown,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::Window => "window",
            Role::Dialog => "dialog",
            Role::Pane => "pane",
            Role::Group => "group",
            Role::Custom => "custom",
            Role::Button => "button",
            Role::SplitButton => "splitbutton",
            Role::Edit => "edit",
            Role::Check => "check",
            Role::Radio => "radio",
            Role::Combo => "combo",
            Role::List => "list",
            Role::Item => "item",
            Role::Tabs => "tabs",
            Role::Tab => "tab",
            Role::MenuBar => "menubar",
            Role::Menu => "menu",
            Role::MenuItem => "menuitem",
            Role::Tree => "tree",
            Role::Node => "node",
            Role::Table => "table",
            Role::Row => "row",
            Role::Cell => "cell",
            Role::Header => "header",
            Role::Link => "link",
            Role::Text => "text",
            Role::Image => "image",
            Role::Slider => "slider",
            Role::Spinner => "spinner",
            Role::Progress => "progress",
            Role::StatusBar => "status",
            Role::ToolBar => "toolbar",
            Role::TitleBar => "titlebar",
            Role::ScrollBar => "scrollbar",
            Role::Separator => "separator",
            Role::Thumb => "thumb",
            Role::Document => "document",
            Role::Tooltip => "tooltip",
            Role::Calendar => "calendar",
            Role::Unknown => "element",
        }
    }

    /// Roles that tell the reader how a region is organised, so they are worth
    /// a line even without a name, provided they contain something.
    pub fn is_structural(self) -> bool {
        matches!(
            self,
            Role::Window
                | Role::Dialog
                | Role::List
                | Role::Tree
                | Role::Table
                | Role::Row
                | Role::Menu
                | Role::MenuBar
                | Role::ToolBar
                | Role::Tabs
                | Role::StatusBar
                | Role::Document
        )
    }

    /// Containers whose long child lists get summarised.
    pub fn is_collection(self) -> bool {
        matches!(self, Role::List | Role::Tree | Role::Table | Role::Menu)
    }
}

macro_rules! bitset {
    ($name:ident : $($flag:ident = $bit:expr),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct $name(pub u16);

        impl $name {
            $(pub const $flag: $name = $name(1 << $bit);)+

            pub fn has(self, other: $name) -> bool {
                self.0 & other.0 != 0
            }
            pub fn set(&mut self, other: $name, on: bool) {
                if on { self.0 |= other.0 } else { self.0 &= !other.0 }
            }
            pub fn any(self) -> bool {
                self.0 != 0
            }
        }

        impl std::ops::BitOr for $name {
            type Output = $name;
            fn bitor(self, rhs: $name) -> $name { $name(self.0 | rhs.0) }
        }
    };
}

bitset!(Flags:
    DISABLED = 0,
    OFFSCREEN = 1,
    FOCUSED = 2,
    SELECTED = 3,
    CHECKED = 4,
    UNCHECKED = 5,
    MIXED = 6,
    EXPANDED = 7,
    COLLAPSED = 8,
    READONLY = 9,
    PASSWORD = 10,
    MODAL = 11,
    // Reachable with Tab. Not printed; used for Tab estimates.
    FOCUSABLE = 12,
);

bitset!(Actions:
    INVOKE = 0,
    TOGGLE = 1,
    SELECT = 2,
    EXPAND = 3,
    VALUE = 4,
    SCROLL = 5,
    RANGE = 6,
);

/// Physical screen pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn center(self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
    pub fn is_empty(self) -> bool {
        self.w <= 0 || self.h <= 0
    }
}

/// One element exactly as a backend saw it.
#[derive(Clone, Debug, Default)]
pub struct Node {
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    pub flags: Flags,
    pub actions: Actions,
    pub rect: Rect,
    /// Backend identity that survives re-reads (UIA RuntimeId). May be empty.
    pub key: String,
    /// Developer-assigned identifier, when the app provides one.
    pub auto_id: String,
    /// Index into the backend's element table for this read.
    pub handle: Option<u32>,
    pub children: Vec<Node>,
}

impl Node {
    pub fn new(role: Role, name: impl Into<String>) -> Self {
        Node {
            role,
            name: name.into(),
            ..Default::default()
        }
    }
}
