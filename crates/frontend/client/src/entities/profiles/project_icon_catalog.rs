//! The complete Lucide icon catalog used by project appearance settings.

#[derive(Clone, Copy)]
pub struct ProjectIconOption {
    pub id: &'static str,
    pub label: &'static str,
    pub data: icondata::Icon,
}

macro_rules! project_icon_option {
    ($id:literal, $label:literal, $data:path) => {
        ProjectIconOption {
            id: $id,
            label: $label,
            data: $data,
        }
    };
}

pub const PROJECT_ICON_OPTIONS: &[ProjectIconOption] = &[
    project_icon_option!("folder-git-2", "Git folder", icondata::LuFolderGit2),
    project_icon_option!("git-branch", "Git branch", icondata::LuGitBranch),
    project_icon_option!("code-2", "Code", icondata::LuCode),
    project_icon_option!("braces", "Braces", icondata::LuBraces),
    project_icon_option!("file-code-2", "Code file", icondata::LuFileCode2),
    project_icon_option!("box", "Box", icondata::LuBox),
    project_icon_option!("package", "Package", icondata::LuPackage),
    project_icon_option!("container", "Container", icondata::LuContainer),
    project_icon_option!("database", "Database", icondata::LuDatabase),
    project_icon_option!("server", "Server", icondata::LuServer),
    project_icon_option!("cloud", "Cloud", icondata::LuCloud),
    project_icon_option!("globe-2", "Globe", icondata::LuGlobe),
    project_icon_option!("cpu", "CPU", icondata::LuCpu),
    project_icon_option!("terminal", "Terminal", icondata::LuSquareTerminal),
    project_icon_option!("bug", "Bug", icondata::LuBug),
    project_icon_option!("flask", "Experiment", icondata::LuFlaskConical),
    project_icon_option!("rocket", "Rocket", icondata::LuRocket),
    project_icon_option!("wrench", "Wrench", icondata::LuWrench),
    project_icon_option!("settings-2", "Settings", icondata::LuSettings2),
    project_icon_option!("layers-3", "Layers", icondata::LuLayers),
    project_icon_option!("workflow", "Workflow", icondata::LuWorkflow),
    project_icon_option!("cable", "Cable", icondata::LuCable),
    project_icon_option!("app-window", "Application", icondata::LuAppWindow),
    project_icon_option!("chart", "Chart", icondata::LuChartNoAxesCombined),
    project_icon_option!("a-arrow-down", "A Arrow Down", icondata::LuAArrowDown),
    project_icon_option!("a-arrow-up", "A Arrow Up", icondata::LuAArrowUp),
    project_icon_option!("a-large-small", "A Large Small", icondata::LuALargeSmall),
    project_icon_option!("accessibility", "Accessibility", icondata::LuAccessibility),
    project_icon_option!("activity", "Activity", icondata::LuActivity),
    project_icon_option!("air-vent", "Air Vent", icondata::LuAirVent),
    project_icon_option!("airplay", "Airplay", icondata::LuAirplay),
    project_icon_option!("alarm-clock", "Alarm Clock", icondata::LuAlarmClock),
    project_icon_option!(
        "alarm-clock-check",
        "Alarm Clock Check",
        icondata::LuAlarmClockCheck
    ),
    project_icon_option!(
        "alarm-clock-minus",
        "Alarm Clock Minus",
        icondata::LuAlarmClockMinus
    ),
    project_icon_option!(
        "alarm-clock-off",
        "Alarm Clock Off",
        icondata::LuAlarmClockOff
    ),
    project_icon_option!(
        "alarm-clock-plus",
        "Alarm Clock Plus",
        icondata::LuAlarmClockPlus
    ),
    project_icon_option!("alarm-smoke", "Alarm Smoke", icondata::LuAlarmSmoke),
    project_icon_option!("album", "Album", icondata::LuAlbum),
    project_icon_option!("align-center", "Align Center", icondata::LuAlignCenter),
    project_icon_option!(
        "align-center-horizontal",
        "Align Center Horizontal",
        icondata::LuAlignCenterHorizontal
    ),
    project_icon_option!(
        "align-center-vertical",
        "Align Center Vertical",
        icondata::LuAlignCenterVertical
    ),
    project_icon_option!(
        "align-end-horizontal",
        "Align End Horizontal",
        icondata::LuAlignEndHorizontal
    ),
    project_icon_option!(
        "align-end-vertical",
        "Align End Vertical",
        icondata::LuAlignEndVertical
    ),
    project_icon_option!(
        "align-horizontal-distribute-center",
        "Align Horizontal Distribute Center",
        icondata::LuAlignHorizontalDistributeCenter
    ),
    project_icon_option!(
        "align-horizontal-distribute-end",
        "Align Horizontal Distribute End",
        icondata::LuAlignHorizontalDistributeEnd
    ),
    project_icon_option!(
        "align-horizontal-distribute-start",
        "Align Horizontal Distribute Start",
        icondata::LuAlignHorizontalDistributeStart
    ),
    project_icon_option!(
        "align-horizontal-justify-center",
        "Align Horizontal Justify Center",
        icondata::LuAlignHorizontalJustifyCenter
    ),
    project_icon_option!(
        "align-horizontal-justify-end",
        "Align Horizontal Justify End",
        icondata::LuAlignHorizontalJustifyEnd
    ),
    project_icon_option!(
        "align-horizontal-justify-start",
        "Align Horizontal Justify Start",
        icondata::LuAlignHorizontalJustifyStart
    ),
    project_icon_option!(
        "align-horizontal-space-around",
        "Align Horizontal Space Around",
        icondata::LuAlignHorizontalSpaceAround
    ),
    project_icon_option!(
        "align-horizontal-space-between",
        "Align Horizontal Space Between",
        icondata::LuAlignHorizontalSpaceBetween
    ),
    project_icon_option!("align-justify", "Align Justify", icondata::LuAlignJustify),
    project_icon_option!("align-left", "Align Left", icondata::LuAlignLeft),
    project_icon_option!("align-right", "Align Right", icondata::LuAlignRight),
    project_icon_option!(
        "align-start-horizontal",
        "Align Start Horizontal",
        icondata::LuAlignStartHorizontal
    ),
    project_icon_option!(
        "align-start-vertical",
        "Align Start Vertical",
        icondata::LuAlignStartVertical
    ),
    project_icon_option!(
        "align-vertical-distribute-center",
        "Align Vertical Distribute Center",
        icondata::LuAlignVerticalDistributeCenter
    ),
    project_icon_option!(
        "align-vertical-distribute-end",
        "Align Vertical Distribute End",
        icondata::LuAlignVerticalDistributeEnd
    ),
    project_icon_option!(
        "align-vertical-distribute-start",
        "Align Vertical Distribute Start",
        icondata::LuAlignVerticalDistributeStart
    ),
    project_icon_option!(
        "align-vertical-justify-center",
        "Align Vertical Justify Center",
        icondata::LuAlignVerticalJustifyCenter
    ),
    project_icon_option!(
        "align-vertical-justify-end",
        "Align Vertical Justify End",
        icondata::LuAlignVerticalJustifyEnd
    ),
    project_icon_option!(
        "align-vertical-justify-start",
        "Align Vertical Justify Start",
        icondata::LuAlignVerticalJustifyStart
    ),
    project_icon_option!(
        "align-vertical-space-around",
        "Align Vertical Space Around",
        icondata::LuAlignVerticalSpaceAround
    ),
    project_icon_option!(
        "align-vertical-space-between",
        "Align Vertical Space Between",
        icondata::LuAlignVerticalSpaceBetween
    ),
    project_icon_option!("ambulance", "Ambulance", icondata::LuAmbulance),
    project_icon_option!("ampersand", "Ampersand", icondata::LuAmpersand),
    project_icon_option!("ampersands", "Ampersands", icondata::LuAmpersands),
    project_icon_option!("amphora", "Amphora", icondata::LuAmphora),
    project_icon_option!("anchor", "Anchor", icondata::LuAnchor),
    project_icon_option!("angry", "Angry", icondata::LuAngry),
    project_icon_option!("annoyed", "Annoyed", icondata::LuAnnoyed),
    project_icon_option!("antenna", "Antenna", icondata::LuAntenna),
    project_icon_option!("anvil", "Anvil", icondata::LuAnvil),
    project_icon_option!("aperture", "Aperture", icondata::LuAperture),
    project_icon_option!("app-window-mac", "App Window Mac", icondata::LuAppWindowMac),
    project_icon_option!("apple", "Apple", icondata::LuApple),
    project_icon_option!("archive", "Archive", icondata::LuArchive),
    project_icon_option!(
        "archive-restore",
        "Archive Restore",
        icondata::LuArchiveRestore
    ),
    project_icon_option!("archive-x", "Archive X", icondata::LuArchiveX),
    project_icon_option!("armchair", "Armchair", icondata::LuArmchair),
    project_icon_option!("arrow-big-down", "Arrow Big Down", icondata::LuArrowBigDown),
    project_icon_option!(
        "arrow-big-down-dash",
        "Arrow Big Down Dash",
        icondata::LuArrowBigDownDash
    ),
    project_icon_option!("arrow-big-left", "Arrow Big Left", icondata::LuArrowBigLeft),
    project_icon_option!(
        "arrow-big-left-dash",
        "Arrow Big Left Dash",
        icondata::LuArrowBigLeftDash
    ),
    project_icon_option!(
        "arrow-big-right",
        "Arrow Big Right",
        icondata::LuArrowBigRight
    ),
    project_icon_option!(
        "arrow-big-right-dash",
        "Arrow Big Right Dash",
        icondata::LuArrowBigRightDash
    ),
    project_icon_option!("arrow-big-up", "Arrow Big Up", icondata::LuArrowBigUp),
    project_icon_option!(
        "arrow-big-up-dash",
        "Arrow Big Up Dash",
        icondata::LuArrowBigUpDash
    ),
    project_icon_option!("arrow-down", "Arrow Down", icondata::LuArrowDown),
    project_icon_option!("arrow-down-01", "Arrow Down 01", icondata::LuArrowDown01),
    project_icon_option!("arrow-down-10", "Arrow Down 10", icondata::LuArrowDown10),
    project_icon_option!("arrow-down-az", "Arrow Down Az", icondata::LuArrowDownAZ),
    project_icon_option!(
        "arrow-down-from-line",
        "Arrow Down From Line",
        icondata::LuArrowDownFromLine
    ),
    project_icon_option!(
        "arrow-down-left",
        "Arrow Down Left",
        icondata::LuArrowDownLeft
    ),
    project_icon_option!(
        "arrow-down-narrow-wide",
        "Arrow Down Narrow Wide",
        icondata::LuArrowDownNarrowWide
    ),
    project_icon_option!(
        "arrow-down-right",
        "Arrow Down Right",
        icondata::LuArrowDownRight
    ),
    project_icon_option!(
        "arrow-down-to-dot",
        "Arrow Down To Dot",
        icondata::LuArrowDownToDot
    ),
    project_icon_option!(
        "arrow-down-to-line",
        "Arrow Down To Line",
        icondata::LuArrowDownToLine
    ),
    project_icon_option!("arrow-down-up", "Arrow Down Up", icondata::LuArrowDownUp),
    project_icon_option!(
        "arrow-down-wide-narrow",
        "Arrow Down Wide Narrow",
        icondata::LuArrowDownWideNarrow
    ),
    project_icon_option!("arrow-down-za", "Arrow Down Za", icondata::LuArrowDownZA),
    project_icon_option!("arrow-left", "Arrow Left", icondata::LuArrowLeft),
    project_icon_option!(
        "arrow-left-from-line",
        "Arrow Left From Line",
        icondata::LuArrowLeftFromLine
    ),
    project_icon_option!(
        "arrow-left-right",
        "Arrow Left Right",
        icondata::LuArrowLeftRight
    ),
    project_icon_option!(
        "arrow-left-to-line",
        "Arrow Left To Line",
        icondata::LuArrowLeftToLine
    ),
    project_icon_option!("arrow-right", "Arrow Right", icondata::LuArrowRight),
    project_icon_option!(
        "arrow-right-from-line",
        "Arrow Right From Line",
        icondata::LuArrowRightFromLine
    ),
    project_icon_option!(
        "arrow-right-left",
        "Arrow Right Left",
        icondata::LuArrowRightLeft
    ),
    project_icon_option!(
        "arrow-right-to-line",
        "Arrow Right To Line",
        icondata::LuArrowRightToLine
    ),
    project_icon_option!("arrow-up", "Arrow Up", icondata::LuArrowUp),
    project_icon_option!("arrow-up-01", "Arrow Up 01", icondata::LuArrowUp01),
    project_icon_option!("arrow-up-10", "Arrow Up 10", icondata::LuArrowUp10),
    project_icon_option!("arrow-up-az", "Arrow Up Az", icondata::LuArrowUpAZ),
    project_icon_option!("arrow-up-down", "Arrow Up Down", icondata::LuArrowUpDown),
    project_icon_option!(
        "arrow-up-from-dot",
        "Arrow Up From Dot",
        icondata::LuArrowUpFromDot
    ),
    project_icon_option!(
        "arrow-up-from-line",
        "Arrow Up From Line",
        icondata::LuArrowUpFromLine
    ),
    project_icon_option!("arrow-up-left", "Arrow Up Left", icondata::LuArrowUpLeft),
    project_icon_option!(
        "arrow-up-narrow-wide",
        "Arrow Up Narrow Wide",
        icondata::LuArrowUpNarrowWide
    ),
    project_icon_option!("arrow-up-right", "Arrow Up Right", icondata::LuArrowUpRight),
    project_icon_option!(
        "arrow-up-to-line",
        "Arrow Up To Line",
        icondata::LuArrowUpToLine
    ),
    project_icon_option!(
        "arrow-up-wide-narrow",
        "Arrow Up Wide Narrow",
        icondata::LuArrowUpWideNarrow
    ),
    project_icon_option!("arrow-up-za", "Arrow Up Za", icondata::LuArrowUpZA),
    project_icon_option!(
        "arrows-up-from-line",
        "Arrows Up From Line",
        icondata::LuArrowsUpFromLine
    ),
    project_icon_option!("asterisk", "Asterisk", icondata::LuAsterisk),
    project_icon_option!("at-sign", "At Sign", icondata::LuAtSign),
    project_icon_option!("atom", "Atom", icondata::LuAtom),
    project_icon_option!("audio-lines", "Audio Lines", icondata::LuAudioLines),
    project_icon_option!(
        "audio-waveform",
        "Audio Waveform",
        icondata::LuAudioWaveform
    ),
    project_icon_option!("award", "Award", icondata::LuAward),
    project_icon_option!("axe", "Axe", icondata::LuAxe),
    project_icon_option!("axis-3-d", "Axis 3 D", icondata::LuAxis3d),
    project_icon_option!("baby", "Baby", icondata::LuBaby),
    project_icon_option!("backpack", "Backpack", icondata::LuBackpack),
    project_icon_option!("badge", "Badge", icondata::LuBadge),
    project_icon_option!("badge-alert", "Badge Alert", icondata::LuBadgeAlert),
    project_icon_option!("badge-cent", "Badge Cent", icondata::LuBadgeCent),
    project_icon_option!("badge-check", "Badge Check", icondata::LuBadgeCheck),
    project_icon_option!(
        "badge-dollar-sign",
        "Badge Dollar Sign",
        icondata::LuBadgeDollarSign
    ),
    project_icon_option!("badge-euro", "Badge Euro", icondata::LuBadgeEuro),
    project_icon_option!("badge-help", "Badge Help", icondata::LuBadgeHelp),
    project_icon_option!(
        "badge-indian-rupee",
        "Badge Indian Rupee",
        icondata::LuBadgeIndianRupee
    ),
    project_icon_option!("badge-info", "Badge Info", icondata::LuBadgeInfo),
    project_icon_option!(
        "badge-japanese-yen",
        "Badge Japanese Yen",
        icondata::LuBadgeJapaneseYen
    ),
    project_icon_option!("badge-minus", "Badge Minus", icondata::LuBadgeMinus),
    project_icon_option!("badge-percent", "Badge Percent", icondata::LuBadgePercent),
    project_icon_option!("badge-plus", "Badge Plus", icondata::LuBadgePlus),
    project_icon_option!(
        "badge-pound-sterling",
        "Badge Pound Sterling",
        icondata::LuBadgePoundSterling
    ),
    project_icon_option!(
        "badge-russian-ruble",
        "Badge Russian Ruble",
        icondata::LuBadgeRussianRuble
    ),
    project_icon_option!(
        "badge-swiss-franc",
        "Badge Swiss Franc",
        icondata::LuBadgeSwissFranc
    ),
    project_icon_option!("badge-x", "Badge X", icondata::LuBadgeX),
    project_icon_option!("baggage-claim", "Baggage Claim", icondata::LuBaggageClaim),
    project_icon_option!("ban", "Ban", icondata::LuBan),
    project_icon_option!("banana", "Banana", icondata::LuBanana),
    project_icon_option!("bandage", "Bandage", icondata::LuBandage),
    project_icon_option!("banknote", "Banknote", icondata::LuBanknote),
    project_icon_option!(
        "banknote-arrow-down",
        "Banknote Arrow Down",
        icondata::LuBanknoteArrowDown
    ),
    project_icon_option!(
        "banknote-arrow-up",
        "Banknote Arrow Up",
        icondata::LuBanknoteArrowUp
    ),
    project_icon_option!("banknote-x", "Banknote X", icondata::LuBanknoteX),
    project_icon_option!("barcode", "Barcode", icondata::LuBarcode),
    project_icon_option!("baseline", "Baseline", icondata::LuBaseline),
    project_icon_option!("bath", "Bath", icondata::LuBath),
    project_icon_option!("battery", "Battery", icondata::LuBattery),
    project_icon_option!(
        "battery-charging",
        "Battery Charging",
        icondata::LuBatteryCharging
    ),
    project_icon_option!("battery-full", "Battery Full", icondata::LuBatteryFull),
    project_icon_option!("battery-low", "Battery Low", icondata::LuBatteryLow),
    project_icon_option!(
        "battery-medium",
        "Battery Medium",
        icondata::LuBatteryMedium
    ),
    project_icon_option!("battery-plus", "Battery Plus", icondata::LuBatteryPlus),
    project_icon_option!(
        "battery-warning",
        "Battery Warning",
        icondata::LuBatteryWarning
    ),
    project_icon_option!("beaker", "Beaker", icondata::LuBeaker),
    project_icon_option!("bean", "Bean", icondata::LuBean),
    project_icon_option!("bean-off", "Bean Off", icondata::LuBeanOff),
    project_icon_option!("bed", "Bed", icondata::LuBed),
    project_icon_option!("bed-double", "Bed Double", icondata::LuBedDouble),
    project_icon_option!("bed-single", "Bed Single", icondata::LuBedSingle),
    project_icon_option!("beef", "Beef", icondata::LuBeef),
    project_icon_option!("beer", "Beer", icondata::LuBeer),
    project_icon_option!("beer-off", "Beer Off", icondata::LuBeerOff),
    project_icon_option!("bell", "Bell", icondata::LuBell),
    project_icon_option!("bell-dot", "Bell Dot", icondata::LuBellDot),
    project_icon_option!("bell-electric", "Bell Electric", icondata::LuBellElectric),
    project_icon_option!("bell-minus", "Bell Minus", icondata::LuBellMinus),
    project_icon_option!("bell-off", "Bell Off", icondata::LuBellOff),
    project_icon_option!("bell-plus", "Bell Plus", icondata::LuBellPlus),
    project_icon_option!("bell-ring", "Bell Ring", icondata::LuBellRing),
    project_icon_option!(
        "between-horizontal-end",
        "Between Horizontal End",
        icondata::LuBetweenHorizontalEnd
    ),
    project_icon_option!(
        "between-horizontal-start",
        "Between Horizontal Start",
        icondata::LuBetweenHorizontalStart
    ),
    project_icon_option!(
        "between-vertical-end",
        "Between Vertical End",
        icondata::LuBetweenVerticalEnd
    ),
    project_icon_option!(
        "between-vertical-start",
        "Between Vertical Start",
        icondata::LuBetweenVerticalStart
    ),
    project_icon_option!("biceps-flexed", "Biceps Flexed", icondata::LuBicepsFlexed),
    project_icon_option!("bike", "Bike", icondata::LuBike),
    project_icon_option!("binary", "Binary", icondata::LuBinary),
    project_icon_option!("binoculars", "Binoculars", icondata::LuBinoculars),
    project_icon_option!("biohazard", "Biohazard", icondata::LuBiohazard),
    project_icon_option!("bird", "Bird", icondata::LuBird),
    project_icon_option!("bitcoin", "Bitcoin", icondata::LuBitcoin),
    project_icon_option!("blend", "Blend", icondata::LuBlend),
    project_icon_option!("blinds", "Blinds", icondata::LuBlinds),
    project_icon_option!("blocks", "Blocks", icondata::LuBlocks),
    project_icon_option!("bluetooth", "Bluetooth", icondata::LuBluetooth),
    project_icon_option!(
        "bluetooth-connected",
        "Bluetooth Connected",
        icondata::LuBluetoothConnected
    ),
    project_icon_option!("bluetooth-off", "Bluetooth Off", icondata::LuBluetoothOff),
    project_icon_option!(
        "bluetooth-searching",
        "Bluetooth Searching",
        icondata::LuBluetoothSearching
    ),
    project_icon_option!("bold", "Bold", icondata::LuBold),
    project_icon_option!("bolt", "Bolt", icondata::LuBolt),
    project_icon_option!("bomb", "Bomb", icondata::LuBomb),
    project_icon_option!("bone", "Bone", icondata::LuBone),
    project_icon_option!("book", "Book", icondata::LuBook),
    project_icon_option!("book-a", "Book A", icondata::LuBookA),
    project_icon_option!("book-audio", "Book Audio", icondata::LuBookAudio),
    project_icon_option!("book-check", "Book Check", icondata::LuBookCheck),
    project_icon_option!("book-copy", "Book Copy", icondata::LuBookCopy),
    project_icon_option!("book-dashed", "Book Dashed", icondata::LuBookDashed),
    project_icon_option!("book-down", "Book Down", icondata::LuBookDown),
    project_icon_option!(
        "book-headphones",
        "Book Headphones",
        icondata::LuBookHeadphones
    ),
    project_icon_option!("book-heart", "Book Heart", icondata::LuBookHeart),
    project_icon_option!("book-image", "Book Image", icondata::LuBookImage),
    project_icon_option!("book-key", "Book Key", icondata::LuBookKey),
    project_icon_option!("book-lock", "Book Lock", icondata::LuBookLock),
    project_icon_option!("book-marked", "Book Marked", icondata::LuBookMarked),
    project_icon_option!("book-minus", "Book Minus", icondata::LuBookMinus),
    project_icon_option!("book-open", "Book Open", icondata::LuBookOpen),
    project_icon_option!(
        "book-open-check",
        "Book Open Check",
        icondata::LuBookOpenCheck
    ),
    project_icon_option!("book-open-text", "Book Open Text", icondata::LuBookOpenText),
    project_icon_option!("book-plus", "Book Plus", icondata::LuBookPlus),
    project_icon_option!("book-text", "Book Text", icondata::LuBookText),
    project_icon_option!("book-type", "Book Type", icondata::LuBookType),
    project_icon_option!("book-up", "Book Up", icondata::LuBookUp),
    project_icon_option!("book-up-2", "Book Up 2", icondata::LuBookUp2),
    project_icon_option!("book-user", "Book User", icondata::LuBookUser),
    project_icon_option!("book-x", "Book X", icondata::LuBookX),
    project_icon_option!("bookmark", "Bookmark", icondata::LuBookmark),
    project_icon_option!(
        "bookmark-check",
        "Bookmark Check",
        icondata::LuBookmarkCheck
    ),
    project_icon_option!(
        "bookmark-minus",
        "Bookmark Minus",
        icondata::LuBookmarkMinus
    ),
    project_icon_option!("bookmark-plus", "Bookmark Plus", icondata::LuBookmarkPlus),
    project_icon_option!("bookmark-x", "Bookmark X", icondata::LuBookmarkX),
    project_icon_option!("boom-box", "Boom Box", icondata::LuBoomBox),
    project_icon_option!("bot", "Bot", icondata::LuBot),
    project_icon_option!(
        "bot-message-square",
        "Bot Message Square",
        icondata::LuBotMessageSquare
    ),
    project_icon_option!("bot-off", "Bot Off", icondata::LuBotOff),
    project_icon_option!("bow-arrow", "Bow Arrow", icondata::LuBowArrow),
    project_icon_option!("boxes", "Boxes", icondata::LuBoxes),
    project_icon_option!("brackets", "Brackets", icondata::LuBrackets),
    project_icon_option!("brain", "Brain", icondata::LuBrain),
    project_icon_option!("brain-circuit", "Brain Circuit", icondata::LuBrainCircuit),
    project_icon_option!("brain-cog", "Brain Cog", icondata::LuBrainCog),
    project_icon_option!("brick-wall", "Brick Wall", icondata::LuBrickWall),
    project_icon_option!(
        "brick-wall-fire",
        "Brick Wall Fire",
        icondata::LuBrickWallFire
    ),
    project_icon_option!("briefcase", "Briefcase", icondata::LuBriefcase),
    project_icon_option!(
        "briefcase-business",
        "Briefcase Business",
        icondata::LuBriefcaseBusiness
    ),
    project_icon_option!(
        "briefcase-conveyor-belt",
        "Briefcase Conveyor Belt",
        icondata::LuBriefcaseConveyorBelt
    ),
    project_icon_option!(
        "briefcase-medical",
        "Briefcase Medical",
        icondata::LuBriefcaseMedical
    ),
    project_icon_option!("bring-to-front", "Bring To Front", icondata::LuBringToFront),
    project_icon_option!("brush", "Brush", icondata::LuBrush),
    project_icon_option!(
        "brush-cleaning",
        "Brush Cleaning",
        icondata::LuBrushCleaning
    ),
    project_icon_option!("bubbles", "Bubbles", icondata::LuBubbles),
    project_icon_option!("bug-off", "Bug Off", icondata::LuBugOff),
    project_icon_option!("bug-play", "Bug Play", icondata::LuBugPlay),
    project_icon_option!("building", "Building", icondata::LuBuilding),
    project_icon_option!("building-2", "Building 2", icondata::LuBuilding2),
    project_icon_option!("bus", "Bus", icondata::LuBus),
    project_icon_option!("bus-front", "Bus Front", icondata::LuBusFront),
    project_icon_option!("cable-car", "Cable Car", icondata::LuCableCar),
    project_icon_option!("cake", "Cake", icondata::LuCake),
    project_icon_option!("cake-slice", "Cake Slice", icondata::LuCakeSlice),
    project_icon_option!("calculator", "Calculator", icondata::LuCalculator),
    project_icon_option!("calendar", "Calendar", icondata::LuCalendar),
    project_icon_option!("calendar-1", "Calendar 1", icondata::LuCalendar1),
    project_icon_option!(
        "calendar-arrow-down",
        "Calendar Arrow Down",
        icondata::LuCalendarArrowDown
    ),
    project_icon_option!(
        "calendar-arrow-up",
        "Calendar Arrow Up",
        icondata::LuCalendarArrowUp
    ),
    project_icon_option!(
        "calendar-check",
        "Calendar Check",
        icondata::LuCalendarCheck
    ),
    project_icon_option!(
        "calendar-check-2",
        "Calendar Check 2",
        icondata::LuCalendarCheck2
    ),
    project_icon_option!(
        "calendar-clock",
        "Calendar Clock",
        icondata::LuCalendarClock
    ),
    project_icon_option!("calendar-cog", "Calendar Cog", icondata::LuCalendarCog),
    project_icon_option!("calendar-days", "Calendar Days", icondata::LuCalendarDays),
    project_icon_option!("calendar-fold", "Calendar Fold", icondata::LuCalendarFold),
    project_icon_option!(
        "calendar-heart",
        "Calendar Heart",
        icondata::LuCalendarHeart
    ),
    project_icon_option!(
        "calendar-minus",
        "Calendar Minus",
        icondata::LuCalendarMinus
    ),
    project_icon_option!(
        "calendar-minus-2",
        "Calendar Minus 2",
        icondata::LuCalendarMinus2
    ),
    project_icon_option!("calendar-off", "Calendar Off", icondata::LuCalendarOff),
    project_icon_option!("calendar-plus", "Calendar Plus", icondata::LuCalendarPlus),
    project_icon_option!(
        "calendar-plus-2",
        "Calendar Plus 2",
        icondata::LuCalendarPlus2
    ),
    project_icon_option!(
        "calendar-range",
        "Calendar Range",
        icondata::LuCalendarRange
    ),
    project_icon_option!(
        "calendar-search",
        "Calendar Search",
        icondata::LuCalendarSearch
    ),
    project_icon_option!("calendar-sync", "Calendar Sync", icondata::LuCalendarSync),
    project_icon_option!("calendar-x", "Calendar X", icondata::LuCalendarX),
    project_icon_option!("calendar-x-2", "Calendar X 2", icondata::LuCalendarX2),
    project_icon_option!("camera", "Camera", icondata::LuCamera),
    project_icon_option!("camera-off", "Camera Off", icondata::LuCameraOff),
    project_icon_option!("candy", "Candy", icondata::LuCandy),
    project_icon_option!("candy-cane", "Candy Cane", icondata::LuCandyCane),
    project_icon_option!("candy-off", "Candy Off", icondata::LuCandyOff),
    project_icon_option!("cannabis", "Cannabis", icondata::LuCannabis),
    project_icon_option!("captions", "Captions", icondata::LuCaptions),
    project_icon_option!("captions-off", "Captions Off", icondata::LuCaptionsOff),
    project_icon_option!("car", "Car", icondata::LuCar),
    project_icon_option!("car-front", "Car Front", icondata::LuCarFront),
    project_icon_option!("car-taxi-front", "Car Taxi Front", icondata::LuCarTaxiFront),
    project_icon_option!("caravan", "Caravan", icondata::LuCaravan),
    project_icon_option!("card-sim", "Card Sim", icondata::LuCardSim),
    project_icon_option!("carrot", "Carrot", icondata::LuCarrot),
    project_icon_option!("case-lower", "Case Lower", icondata::LuCaseLower),
    project_icon_option!(
        "case-sensitive",
        "Case Sensitive",
        icondata::LuCaseSensitive
    ),
    project_icon_option!("case-upper", "Case Upper", icondata::LuCaseUpper),
    project_icon_option!("cassette-tape", "Cassette Tape", icondata::LuCassetteTape),
    project_icon_option!("cast", "Cast", icondata::LuCast),
    project_icon_option!("castle", "Castle", icondata::LuCastle),
    project_icon_option!("cat", "Cat", icondata::LuCat),
    project_icon_option!("cctv", "Cctv", icondata::LuCctv),
    project_icon_option!("chart-area", "Chart Area", icondata::LuChartArea),
    project_icon_option!("chart-bar", "Chart Bar", icondata::LuChartBar),
    project_icon_option!("chart-bar-big", "Chart Bar Big", icondata::LuChartBarBig),
    project_icon_option!(
        "chart-bar-decreasing",
        "Chart Bar Decreasing",
        icondata::LuChartBarDecreasing
    ),
    project_icon_option!(
        "chart-bar-increasing",
        "Chart Bar Increasing",
        icondata::LuChartBarIncreasing
    ),
    project_icon_option!(
        "chart-bar-stacked",
        "Chart Bar Stacked",
        icondata::LuChartBarStacked
    ),
    project_icon_option!(
        "chart-candlestick",
        "Chart Candlestick",
        icondata::LuChartCandlestick
    ),
    project_icon_option!("chart-column", "Chart Column", icondata::LuChartColumn),
    project_icon_option!(
        "chart-column-big",
        "Chart Column Big",
        icondata::LuChartColumnBig
    ),
    project_icon_option!(
        "chart-column-decreasing",
        "Chart Column Decreasing",
        icondata::LuChartColumnDecreasing
    ),
    project_icon_option!(
        "chart-column-increasing",
        "Chart Column Increasing",
        icondata::LuChartColumnIncreasing
    ),
    project_icon_option!(
        "chart-column-stacked",
        "Chart Column Stacked",
        icondata::LuChartColumnStacked
    ),
    project_icon_option!("chart-gantt", "Chart Gantt", icondata::LuChartGantt),
    project_icon_option!("chart-line", "Chart Line", icondata::LuChartLine),
    project_icon_option!("chart-network", "Chart Network", icondata::LuChartNetwork),
    project_icon_option!(
        "chart-no-axes-column",
        "Chart No Axes Column",
        icondata::LuChartNoAxesColumn
    ),
    project_icon_option!(
        "chart-no-axes-column-decreasing",
        "Chart No Axes Column Decreasing",
        icondata::LuChartNoAxesColumnDecreasing
    ),
    project_icon_option!(
        "chart-no-axes-column-increasing",
        "Chart No Axes Column Increasing",
        icondata::LuChartNoAxesColumnIncreasing
    ),
    project_icon_option!(
        "chart-no-axes-combined",
        "Chart No Axes Combined",
        icondata::LuChartNoAxesCombined
    ),
    project_icon_option!(
        "chart-no-axes-gantt",
        "Chart No Axes Gantt",
        icondata::LuChartNoAxesGantt
    ),
    project_icon_option!("chart-pie", "Chart Pie", icondata::LuChartPie),
    project_icon_option!("chart-scatter", "Chart Scatter", icondata::LuChartScatter),
    project_icon_option!("chart-spline", "Chart Spline", icondata::LuChartSpline),
    project_icon_option!("check", "Check", icondata::LuCheck),
    project_icon_option!("check-check", "Check Check", icondata::LuCheckCheck),
    project_icon_option!("check-line", "Check Line", icondata::LuCheckLine),
    project_icon_option!("chef-hat", "Chef Hat", icondata::LuChefHat),
    project_icon_option!("cherry", "Cherry", icondata::LuCherry),
    project_icon_option!("chevron-down", "Chevron Down", icondata::LuChevronDown),
    project_icon_option!("chevron-first", "Chevron First", icondata::LuChevronFirst),
    project_icon_option!("chevron-last", "Chevron Last", icondata::LuChevronLast),
    project_icon_option!("chevron-left", "Chevron Left", icondata::LuChevronLeft),
    project_icon_option!("chevron-right", "Chevron Right", icondata::LuChevronRight),
    project_icon_option!("chevron-up", "Chevron Up", icondata::LuChevronUp),
    project_icon_option!("chevrons-down", "Chevrons Down", icondata::LuChevronsDown),
    project_icon_option!(
        "chevrons-down-up",
        "Chevrons Down Up",
        icondata::LuChevronsDownUp
    ),
    project_icon_option!("chevrons-left", "Chevrons Left", icondata::LuChevronsLeft),
    project_icon_option!(
        "chevrons-left-right",
        "Chevrons Left Right",
        icondata::LuChevronsLeftRight
    ),
    project_icon_option!(
        "chevrons-left-right-ellipsis",
        "Chevrons Left Right Ellipsis",
        icondata::LuChevronsLeftRightEllipsis
    ),
    project_icon_option!(
        "chevrons-right",
        "Chevrons Right",
        icondata::LuChevronsRight
    ),
    project_icon_option!(
        "chevrons-right-left",
        "Chevrons Right Left",
        icondata::LuChevronsRightLeft
    ),
    project_icon_option!("chevrons-up", "Chevrons Up", icondata::LuChevronsUp),
    project_icon_option!(
        "chevrons-up-down",
        "Chevrons Up Down",
        icondata::LuChevronsUpDown
    ),
    project_icon_option!("chrome", "Chrome", icondata::LuChrome),
    project_icon_option!("church", "Church", icondata::LuChurch),
    project_icon_option!("cigarette", "Cigarette", icondata::LuCigarette),
    project_icon_option!("cigarette-off", "Cigarette Off", icondata::LuCigaretteOff),
    project_icon_option!("circle", "Circle", icondata::LuCircle),
    project_icon_option!("circle-alert", "Circle Alert", icondata::LuCircleAlert),
    project_icon_option!(
        "circle-arrow-down",
        "Circle Arrow Down",
        icondata::LuCircleArrowDown
    ),
    project_icon_option!(
        "circle-arrow-left",
        "Circle Arrow Left",
        icondata::LuCircleArrowLeft
    ),
    project_icon_option!(
        "circle-arrow-out-down-left",
        "Circle Arrow Out Down Left",
        icondata::LuCircleArrowOutDownLeft
    ),
    project_icon_option!(
        "circle-arrow-out-down-right",
        "Circle Arrow Out Down Right",
        icondata::LuCircleArrowOutDownRight
    ),
    project_icon_option!(
        "circle-arrow-out-up-left",
        "Circle Arrow Out Up Left",
        icondata::LuCircleArrowOutUpLeft
    ),
    project_icon_option!(
        "circle-arrow-out-up-right",
        "Circle Arrow Out Up Right",
        icondata::LuCircleArrowOutUpRight
    ),
    project_icon_option!(
        "circle-arrow-right",
        "Circle Arrow Right",
        icondata::LuCircleArrowRight
    ),
    project_icon_option!(
        "circle-arrow-up",
        "Circle Arrow Up",
        icondata::LuCircleArrowUp
    ),
    project_icon_option!("circle-check", "Circle Check", icondata::LuCircleCheck),
    project_icon_option!(
        "circle-check-big",
        "Circle Check Big",
        icondata::LuCircleCheckBig
    ),
    project_icon_option!(
        "circle-chevron-down",
        "Circle Chevron Down",
        icondata::LuCircleChevronDown
    ),
    project_icon_option!(
        "circle-chevron-left",
        "Circle Chevron Left",
        icondata::LuCircleChevronLeft
    ),
    project_icon_option!(
        "circle-chevron-right",
        "Circle Chevron Right",
        icondata::LuCircleChevronRight
    ),
    project_icon_option!(
        "circle-chevron-up",
        "Circle Chevron Up",
        icondata::LuCircleChevronUp
    ),
    project_icon_option!("circle-dashed", "Circle Dashed", icondata::LuCircleDashed),
    project_icon_option!("circle-divide", "Circle Divide", icondata::LuCircleDivide),
    project_icon_option!(
        "circle-dollar-sign",
        "Circle Dollar Sign",
        icondata::LuCircleDollarSign
    ),
    project_icon_option!("circle-dot", "Circle Dot", icondata::LuCircleDot),
    project_icon_option!(
        "circle-dot-dashed",
        "Circle Dot Dashed",
        icondata::LuCircleDotDashed
    ),
    project_icon_option!(
        "circle-ellipsis",
        "Circle Ellipsis",
        icondata::LuCircleEllipsis
    ),
    project_icon_option!("circle-equal", "Circle Equal", icondata::LuCircleEqual),
    project_icon_option!(
        "circle-fading-arrow-up",
        "Circle Fading Arrow Up",
        icondata::LuCircleFadingArrowUp
    ),
    project_icon_option!(
        "circle-fading-plus",
        "Circle Fading Plus",
        icondata::LuCircleFadingPlus
    ),
    project_icon_option!("circle-gauge", "Circle Gauge", icondata::LuCircleGauge),
    project_icon_option!("circle-help", "Circle Help", icondata::LuCircleHelp),
    project_icon_option!("circle-minus", "Circle Minus", icondata::LuCircleMinus),
    project_icon_option!("circle-off", "Circle Off", icondata::LuCircleOff),
    project_icon_option!(
        "circle-parking",
        "Circle Parking",
        icondata::LuCircleParking
    ),
    project_icon_option!(
        "circle-parking-off",
        "Circle Parking Off",
        icondata::LuCircleParkingOff
    ),
    project_icon_option!("circle-pause", "Circle Pause", icondata::LuCirclePause),
    project_icon_option!(
        "circle-percent",
        "Circle Percent",
        icondata::LuCirclePercent
    ),
    project_icon_option!("circle-play", "Circle Play", icondata::LuCirclePlay),
    project_icon_option!("circle-plus", "Circle Plus", icondata::LuCirclePlus),
    project_icon_option!(
        "circle-pound-sterling",
        "Circle Pound Sterling",
        icondata::LuCirclePoundSterling
    ),
    project_icon_option!("circle-power", "Circle Power", icondata::LuCirclePower),
    project_icon_option!("circle-slash", "Circle Slash", icondata::LuCircleSlash),
    project_icon_option!("circle-slash-2", "Circle Slash 2", icondata::LuCircleSlash2),
    project_icon_option!("circle-small", "Circle Small", icondata::LuCircleSmall),
    project_icon_option!("circle-stop", "Circle Stop", icondata::LuCircleStop),
    project_icon_option!("circle-user", "Circle User", icondata::LuCircleUser),
    project_icon_option!(
        "circle-user-round",
        "Circle User Round",
        icondata::LuCircleUserRound
    ),
    project_icon_option!("circle-x", "Circle X", icondata::LuCircleX),
    project_icon_option!("circuit-board", "Circuit Board", icondata::LuCircuitBoard),
    project_icon_option!("citrus", "Citrus", icondata::LuCitrus),
    project_icon_option!("clapperboard", "Clapperboard", icondata::LuClapperboard),
    project_icon_option!("clipboard", "Clipboard", icondata::LuClipboard),
    project_icon_option!(
        "clipboard-check",
        "Clipboard Check",
        icondata::LuClipboardCheck
    ),
    project_icon_option!(
        "clipboard-copy",
        "Clipboard Copy",
        icondata::LuClipboardCopy
    ),
    project_icon_option!(
        "clipboard-list",
        "Clipboard List",
        icondata::LuClipboardList
    ),
    project_icon_option!(
        "clipboard-minus",
        "Clipboard Minus",
        icondata::LuClipboardMinus
    ),
    project_icon_option!(
        "clipboard-paste",
        "Clipboard Paste",
        icondata::LuClipboardPaste
    ),
    project_icon_option!("clipboard-pen", "Clipboard Pen", icondata::LuClipboardPen),
    project_icon_option!(
        "clipboard-pen-line",
        "Clipboard Pen Line",
        icondata::LuClipboardPenLine
    ),
    project_icon_option!(
        "clipboard-plus",
        "Clipboard Plus",
        icondata::LuClipboardPlus
    ),
    project_icon_option!(
        "clipboard-type",
        "Clipboard Type",
        icondata::LuClipboardType
    ),
    project_icon_option!("clipboard-x", "Clipboard X", icondata::LuClipboardX),
    project_icon_option!("clock", "Clock", icondata::LuClock),
    project_icon_option!("clock-1", "Clock 1", icondata::LuClock1),
    project_icon_option!("clock-10", "Clock 10", icondata::LuClock10),
    project_icon_option!("clock-11", "Clock 11", icondata::LuClock11),
    project_icon_option!("clock-12", "Clock 12", icondata::LuClock12),
    project_icon_option!("clock-2", "Clock 2", icondata::LuClock2),
    project_icon_option!("clock-3", "Clock 3", icondata::LuClock3),
    project_icon_option!("clock-4", "Clock 4", icondata::LuClock4),
    project_icon_option!("clock-5", "Clock 5", icondata::LuClock5),
    project_icon_option!("clock-6", "Clock 6", icondata::LuClock6),
    project_icon_option!("clock-7", "Clock 7", icondata::LuClock7),
    project_icon_option!("clock-8", "Clock 8", icondata::LuClock8),
    project_icon_option!("clock-9", "Clock 9", icondata::LuClock9),
    project_icon_option!("clock-alert", "Clock Alert", icondata::LuClockAlert),
    project_icon_option!(
        "clock-arrow-down",
        "Clock Arrow Down",
        icondata::LuClockArrowDown
    ),
    project_icon_option!("clock-arrow-up", "Clock Arrow Up", icondata::LuClockArrowUp),
    project_icon_option!("clock-fading", "Clock Fading", icondata::LuClockFading),
    project_icon_option!("clock-plus", "Clock Plus", icondata::LuClockPlus),
    project_icon_option!("cloud-alert", "Cloud Alert", icondata::LuCloudAlert),
    project_icon_option!("cloud-check", "Cloud Check", icondata::LuCloudCheck),
    project_icon_option!("cloud-cog", "Cloud Cog", icondata::LuCloudCog),
    project_icon_option!(
        "cloud-download",
        "Cloud Download",
        icondata::LuCloudDownload
    ),
    project_icon_option!("cloud-drizzle", "Cloud Drizzle", icondata::LuCloudDrizzle),
    project_icon_option!("cloud-fog", "Cloud Fog", icondata::LuCloudFog),
    project_icon_option!("cloud-hail", "Cloud Hail", icondata::LuCloudHail),
    project_icon_option!(
        "cloud-lightning",
        "Cloud Lightning",
        icondata::LuCloudLightning
    ),
    project_icon_option!("cloud-moon", "Cloud Moon", icondata::LuCloudMoon),
    project_icon_option!(
        "cloud-moon-rain",
        "Cloud Moon Rain",
        icondata::LuCloudMoonRain
    ),
    project_icon_option!("cloud-off", "Cloud Off", icondata::LuCloudOff),
    project_icon_option!("cloud-rain", "Cloud Rain", icondata::LuCloudRain),
    project_icon_option!(
        "cloud-rain-wind",
        "Cloud Rain Wind",
        icondata::LuCloudRainWind
    ),
    project_icon_option!("cloud-snow", "Cloud Snow", icondata::LuCloudSnow),
    project_icon_option!("cloud-sun", "Cloud Sun", icondata::LuCloudSun),
    project_icon_option!("cloud-sun-rain", "Cloud Sun Rain", icondata::LuCloudSunRain),
    project_icon_option!("cloud-upload", "Cloud Upload", icondata::LuCloudUpload),
    project_icon_option!("cloudy", "Cloudy", icondata::LuCloudy),
    project_icon_option!("clover", "Clover", icondata::LuClover),
    project_icon_option!("club", "Club", icondata::LuClub),
    project_icon_option!("code", "Code", icondata::LuCode),
    project_icon_option!("code-xml", "Code Xml", icondata::LuCodeXml),
    project_icon_option!("codepen", "Codepen", icondata::LuCodepen),
    project_icon_option!("codesandbox", "Codesandbox", icondata::LuCodesandbox),
    project_icon_option!("coffee", "Coffee", icondata::LuCoffee),
    project_icon_option!("cog", "Cog", icondata::LuCog),
    project_icon_option!("coins", "Coins", icondata::LuCoins),
    project_icon_option!("columns-2", "Columns 2", icondata::LuColumns2),
    project_icon_option!("columns-3", "Columns 3", icondata::LuColumns3),
    project_icon_option!("columns-3-cog", "Columns 3 Cog", icondata::LuColumns3Cog),
    project_icon_option!("columns-4", "Columns 4", icondata::LuColumns4),
    project_icon_option!("combine", "Combine", icondata::LuCombine),
    project_icon_option!("command", "Command", icondata::LuCommand),
    project_icon_option!("compass", "Compass", icondata::LuCompass),
    project_icon_option!("component", "Component", icondata::LuComponent),
    project_icon_option!("computer", "Computer", icondata::LuComputer),
    project_icon_option!(
        "concierge-bell",
        "Concierge Bell",
        icondata::LuConciergeBell
    ),
    project_icon_option!("cone", "Cone", icondata::LuCone),
    project_icon_option!("construction", "Construction", icondata::LuConstruction),
    project_icon_option!("contact", "Contact", icondata::LuContact),
    project_icon_option!("contact-round", "Contact Round", icondata::LuContactRound),
    project_icon_option!("contrast", "Contrast", icondata::LuContrast),
    project_icon_option!("cookie", "Cookie", icondata::LuCookie),
    project_icon_option!("cooking-pot", "Cooking Pot", icondata::LuCookingPot),
    project_icon_option!("copy", "Copy", icondata::LuCopy),
    project_icon_option!("copy-check", "Copy Check", icondata::LuCopyCheck),
    project_icon_option!("copy-minus", "Copy Minus", icondata::LuCopyMinus),
    project_icon_option!("copy-plus", "Copy Plus", icondata::LuCopyPlus),
    project_icon_option!("copy-slash", "Copy Slash", icondata::LuCopySlash),
    project_icon_option!("copy-x", "Copy X", icondata::LuCopyX),
    project_icon_option!("copyleft", "Copyleft", icondata::LuCopyleft),
    project_icon_option!("copyright", "Copyright", icondata::LuCopyright),
    project_icon_option!(
        "corner-down-left",
        "Corner Down Left",
        icondata::LuCornerDownLeft
    ),
    project_icon_option!(
        "corner-down-right",
        "Corner Down Right",
        icondata::LuCornerDownRight
    ),
    project_icon_option!(
        "corner-left-down",
        "Corner Left Down",
        icondata::LuCornerLeftDown
    ),
    project_icon_option!("corner-left-up", "Corner Left Up", icondata::LuCornerLeftUp),
    project_icon_option!(
        "corner-right-down",
        "Corner Right Down",
        icondata::LuCornerRightDown
    ),
    project_icon_option!(
        "corner-right-up",
        "Corner Right Up",
        icondata::LuCornerRightUp
    ),
    project_icon_option!("corner-up-left", "Corner Up Left", icondata::LuCornerUpLeft),
    project_icon_option!(
        "corner-up-right",
        "Corner Up Right",
        icondata::LuCornerUpRight
    ),
    project_icon_option!(
        "creative-commons",
        "Creative Commons",
        icondata::LuCreativeCommons
    ),
    project_icon_option!("credit-card", "Credit Card", icondata::LuCreditCard),
    project_icon_option!("croissant", "Croissant", icondata::LuCroissant),
    project_icon_option!("crop", "Crop", icondata::LuCrop),
    project_icon_option!("cross", "Cross", icondata::LuCross),
    project_icon_option!("crosshair", "Crosshair", icondata::LuCrosshair),
    project_icon_option!("crown", "Crown", icondata::LuCrown),
    project_icon_option!("cuboid", "Cuboid", icondata::LuCuboid),
    project_icon_option!("cup-soda", "Cup Soda", icondata::LuCupSoda),
    project_icon_option!("currency", "Currency", icondata::LuCurrency),
    project_icon_option!("cylinder", "Cylinder", icondata::LuCylinder),
    project_icon_option!("dam", "Dam", icondata::LuDam),
    project_icon_option!(
        "database-backup",
        "Database Backup",
        icondata::LuDatabaseBackup
    ),
    project_icon_option!("database-zap", "Database Zap", icondata::LuDatabaseZap),
    project_icon_option!(
        "decimals-arrow-left",
        "Decimals Arrow Left",
        icondata::LuDecimalsArrowLeft
    ),
    project_icon_option!(
        "decimals-arrow-right",
        "Decimals Arrow Right",
        icondata::LuDecimalsArrowRight
    ),
    project_icon_option!("delete", "Delete", icondata::LuDelete),
    project_icon_option!("dessert", "Dessert", icondata::LuDessert),
    project_icon_option!("diameter", "Diameter", icondata::LuDiameter),
    project_icon_option!("diamond", "Diamond", icondata::LuDiamond),
    project_icon_option!("diamond-minus", "Diamond Minus", icondata::LuDiamondMinus),
    project_icon_option!(
        "diamond-percent",
        "Diamond Percent",
        icondata::LuDiamondPercent
    ),
    project_icon_option!("diamond-plus", "Diamond Plus", icondata::LuDiamondPlus),
    project_icon_option!("dice-1", "Dice 1", icondata::LuDice1),
    project_icon_option!("dice-2", "Dice 2", icondata::LuDice2),
    project_icon_option!("dice-3", "Dice 3", icondata::LuDice3),
    project_icon_option!("dice-4", "Dice 4", icondata::LuDice4),
    project_icon_option!("dice-5", "Dice 5", icondata::LuDice5),
    project_icon_option!("dice-6", "Dice 6", icondata::LuDice6),
    project_icon_option!("dices", "Dices", icondata::LuDices),
    project_icon_option!("diff", "Diff", icondata::LuDiff),
    project_icon_option!("disc", "Disc", icondata::LuDisc),
    project_icon_option!("disc-2", "Disc 2", icondata::LuDisc2),
    project_icon_option!("disc-3", "Disc 3", icondata::LuDisc3),
    project_icon_option!("disc-album", "Disc Album", icondata::LuDiscAlbum),
    project_icon_option!("divide", "Divide", icondata::LuDivide),
    project_icon_option!("dna", "Dna", icondata::LuDna),
    project_icon_option!("dna-off", "Dna Off", icondata::LuDnaOff),
    project_icon_option!("dock", "Dock", icondata::LuDock),
    project_icon_option!("dog", "Dog", icondata::LuDog),
    project_icon_option!("dollar-sign", "Dollar Sign", icondata::LuDollarSign),
    project_icon_option!("donut", "Donut", icondata::LuDonut),
    project_icon_option!("door-closed", "Door Closed", icondata::LuDoorClosed),
    project_icon_option!(
        "door-closed-locked",
        "Door Closed Locked",
        icondata::LuDoorClosedLocked
    ),
    project_icon_option!("door-open", "Door Open", icondata::LuDoorOpen),
    project_icon_option!("dot", "Dot", icondata::LuDot),
    project_icon_option!("download", "Download", icondata::LuDownload),
    project_icon_option!(
        "drafting-compass",
        "Drafting Compass",
        icondata::LuDraftingCompass
    ),
    project_icon_option!("drama", "Drama", icondata::LuDrama),
    project_icon_option!("dribbble", "Dribbble", icondata::LuDribbble),
    project_icon_option!("drill", "Drill", icondata::LuDrill),
    project_icon_option!("droplet", "Droplet", icondata::LuDroplet),
    project_icon_option!("droplet-off", "Droplet Off", icondata::LuDropletOff),
    project_icon_option!("droplets", "Droplets", icondata::LuDroplets),
    project_icon_option!("drum", "Drum", icondata::LuDrum),
    project_icon_option!("drumstick", "Drumstick", icondata::LuDrumstick),
    project_icon_option!("dumbbell", "Dumbbell", icondata::LuDumbbell),
    project_icon_option!("ear", "Ear", icondata::LuEar),
    project_icon_option!("ear-off", "Ear Off", icondata::LuEarOff),
    project_icon_option!("earth", "Earth", icondata::LuEarth),
    project_icon_option!("earth-lock", "Earth Lock", icondata::LuEarthLock),
    project_icon_option!("eclipse", "Eclipse", icondata::LuEclipse),
    project_icon_option!("egg", "Egg", icondata::LuEgg),
    project_icon_option!("egg-fried", "Egg Fried", icondata::LuEggFried),
    project_icon_option!("egg-off", "Egg Off", icondata::LuEggOff),
    project_icon_option!("ellipsis", "Ellipsis", icondata::LuEllipsis),
    project_icon_option!(
        "ellipsis-vertical",
        "Ellipsis Vertical",
        icondata::LuEllipsisVertical
    ),
    project_icon_option!("equal", "Equal", icondata::LuEqual),
    project_icon_option!(
        "equal-approximately",
        "Equal Approximately",
        icondata::LuEqualApproximately
    ),
    project_icon_option!("equal-not", "Equal Not", icondata::LuEqualNot),
    project_icon_option!("eraser", "Eraser", icondata::LuEraser),
    project_icon_option!("ethernet-port", "Ethernet Port", icondata::LuEthernetPort),
    project_icon_option!("euro", "Euro", icondata::LuEuro),
    project_icon_option!("expand", "Expand", icondata::LuExpand),
    project_icon_option!("external-link", "External Link", icondata::LuExternalLink),
    project_icon_option!("eye", "Eye", icondata::LuEye),
    project_icon_option!("eye-closed", "Eye Closed", icondata::LuEyeClosed),
    project_icon_option!("eye-off", "Eye Off", icondata::LuEyeOff),
    project_icon_option!("facebook", "Facebook", icondata::LuFacebook),
    project_icon_option!("factory", "Factory", icondata::LuFactory),
    project_icon_option!("fan", "Fan", icondata::LuFan),
    project_icon_option!("fast-forward", "Fast Forward", icondata::LuFastForward),
    project_icon_option!("feather", "Feather", icondata::LuFeather),
    project_icon_option!("fence", "Fence", icondata::LuFence),
    project_icon_option!("ferris-wheel", "Ferris Wheel", icondata::LuFerrisWheel),
    project_icon_option!("figma", "Figma", icondata::LuFigma),
    project_icon_option!("file", "File", icondata::LuFile),
    project_icon_option!("file-archive", "File Archive", icondata::LuFileArchive),
    project_icon_option!("file-audio", "File Audio", icondata::LuFileAudio),
    project_icon_option!("file-audio-2", "File Audio 2", icondata::LuFileAudio2),
    project_icon_option!("file-axis-3-d", "File Axis 3 D", icondata::LuFileAxis3d),
    project_icon_option!("file-badge", "File Badge", icondata::LuFileBadge),
    project_icon_option!("file-badge-2", "File Badge 2", icondata::LuFileBadge2),
    project_icon_option!("file-box", "File Box", icondata::LuFileBox),
    project_icon_option!(
        "file-chart-column",
        "File Chart Column",
        icondata::LuFileChartColumn
    ),
    project_icon_option!(
        "file-chart-column-increasing",
        "File Chart Column Increasing",
        icondata::LuFileChartColumnIncreasing
    ),
    project_icon_option!(
        "file-chart-line",
        "File Chart Line",
        icondata::LuFileChartLine
    ),
    project_icon_option!("file-chart-pie", "File Chart Pie", icondata::LuFileChartPie),
    project_icon_option!("file-check", "File Check", icondata::LuFileCheck),
    project_icon_option!("file-check-2", "File Check 2", icondata::LuFileCheck2),
    project_icon_option!("file-clock", "File Clock", icondata::LuFileClock),
    project_icon_option!("file-code", "File Code", icondata::LuFileCode),
    project_icon_option!("file-cog", "File Cog", icondata::LuFileCog),
    project_icon_option!("file-diff", "File Diff", icondata::LuFileDiff),
    project_icon_option!("file-digit", "File Digit", icondata::LuFileDigit),
    project_icon_option!("file-down", "File Down", icondata::LuFileDown),
    project_icon_option!("file-heart", "File Heart", icondata::LuFileHeart),
    project_icon_option!("file-image", "File Image", icondata::LuFileImage),
    project_icon_option!("file-input", "File Input", icondata::LuFileInput),
    project_icon_option!("file-json", "File Json", icondata::LuFileJson),
    project_icon_option!("file-json-2", "File Json 2", icondata::LuFileJson2),
    project_icon_option!("file-key", "File Key", icondata::LuFileKey),
    project_icon_option!("file-key-2", "File Key 2", icondata::LuFileKey2),
    project_icon_option!("file-lock", "File Lock", icondata::LuFileLock),
    project_icon_option!("file-lock-2", "File Lock 2", icondata::LuFileLock2),
    project_icon_option!("file-minus", "File Minus", icondata::LuFileMinus),
    project_icon_option!("file-minus-2", "File Minus 2", icondata::LuFileMinus2),
    project_icon_option!("file-music", "File Music", icondata::LuFileMusic),
    project_icon_option!("file-output", "File Output", icondata::LuFileOutput),
    project_icon_option!("file-pen", "File Pen", icondata::LuFilePen),
    project_icon_option!("file-pen-line", "File Pen Line", icondata::LuFilePenLine),
    project_icon_option!("file-plus", "File Plus", icondata::LuFilePlus),
    project_icon_option!("file-plus-2", "File Plus 2", icondata::LuFilePlus2),
    project_icon_option!("file-question", "File Question", icondata::LuFileQuestion),
    project_icon_option!("file-scan", "File Scan", icondata::LuFileScan),
    project_icon_option!("file-search", "File Search", icondata::LuFileSearch),
    project_icon_option!("file-search-2", "File Search 2", icondata::LuFileSearch2),
    project_icon_option!("file-sliders", "File Sliders", icondata::LuFileSliders),
    project_icon_option!(
        "file-spreadsheet",
        "File Spreadsheet",
        icondata::LuFileSpreadsheet
    ),
    project_icon_option!("file-stack", "File Stack", icondata::LuFileStack),
    project_icon_option!("file-symlink", "File Symlink", icondata::LuFileSymlink),
    project_icon_option!("file-terminal", "File Terminal", icondata::LuFileTerminal),
    project_icon_option!("file-text", "File Text", icondata::LuFileText),
    project_icon_option!("file-type", "File Type", icondata::LuFileType),
    project_icon_option!("file-type-2", "File Type 2", icondata::LuFileType2),
    project_icon_option!("file-up", "File Up", icondata::LuFileUp),
    project_icon_option!("file-user", "File User", icondata::LuFileUser),
    project_icon_option!("file-video", "File Video", icondata::LuFileVideo),
    project_icon_option!("file-video-2", "File Video 2", icondata::LuFileVideo2),
    project_icon_option!("file-volume", "File Volume", icondata::LuFileVolume),
    project_icon_option!("file-volume-2", "File Volume 2", icondata::LuFileVolume2),
    project_icon_option!("file-warning", "File Warning", icondata::LuFileWarning),
    project_icon_option!("file-x", "File X", icondata::LuFileX),
    project_icon_option!("file-x-2", "File X 2", icondata::LuFileX2),
    project_icon_option!("files", "Files", icondata::LuFiles),
    project_icon_option!("film", "Film", icondata::LuFilm),
    project_icon_option!("fingerprint", "Fingerprint", icondata::LuFingerprint),
    project_icon_option!(
        "fire-extinguisher",
        "Fire Extinguisher",
        icondata::LuFireExtinguisher
    ),
    project_icon_option!("fish", "Fish", icondata::LuFish),
    project_icon_option!("fish-off", "Fish Off", icondata::LuFishOff),
    project_icon_option!("fish-symbol", "Fish Symbol", icondata::LuFishSymbol),
    project_icon_option!("flag", "Flag", icondata::LuFlag),
    project_icon_option!("flag-off", "Flag Off", icondata::LuFlagOff),
    project_icon_option!(
        "flag-triangle-left",
        "Flag Triangle Left",
        icondata::LuFlagTriangleLeft
    ),
    project_icon_option!(
        "flag-triangle-right",
        "Flag Triangle Right",
        icondata::LuFlagTriangleRight
    ),
    project_icon_option!("flame", "Flame", icondata::LuFlame),
    project_icon_option!(
        "flame-kindling",
        "Flame Kindling",
        icondata::LuFlameKindling
    ),
    project_icon_option!("flashlight", "Flashlight", icondata::LuFlashlight),
    project_icon_option!(
        "flashlight-off",
        "Flashlight Off",
        icondata::LuFlashlightOff
    ),
    project_icon_option!("flask-conical", "Flask Conical", icondata::LuFlaskConical),
    project_icon_option!(
        "flask-conical-off",
        "Flask Conical Off",
        icondata::LuFlaskConicalOff
    ),
    project_icon_option!("flask-round", "Flask Round", icondata::LuFlaskRound),
    project_icon_option!(
        "flip-horizontal",
        "Flip Horizontal",
        icondata::LuFlipHorizontal
    ),
    project_icon_option!(
        "flip-horizontal-2",
        "Flip Horizontal 2",
        icondata::LuFlipHorizontal2
    ),
    project_icon_option!("flip-vertical", "Flip Vertical", icondata::LuFlipVertical),
    project_icon_option!(
        "flip-vertical-2",
        "Flip Vertical 2",
        icondata::LuFlipVertical2
    ),
    project_icon_option!("flower", "Flower", icondata::LuFlower),
    project_icon_option!("flower-2", "Flower 2", icondata::LuFlower2),
    project_icon_option!("focus", "Focus", icondata::LuFocus),
    project_icon_option!(
        "fold-horizontal",
        "Fold Horizontal",
        icondata::LuFoldHorizontal
    ),
    project_icon_option!("fold-vertical", "Fold Vertical", icondata::LuFoldVertical),
    project_icon_option!("folder", "Folder", icondata::LuFolder),
    project_icon_option!(
        "folder-archive",
        "Folder Archive",
        icondata::LuFolderArchive
    ),
    project_icon_option!("folder-check", "Folder Check", icondata::LuFolderCheck),
    project_icon_option!("folder-clock", "Folder Clock", icondata::LuFolderClock),
    project_icon_option!("folder-closed", "Folder Closed", icondata::LuFolderClosed),
    project_icon_option!("folder-code", "Folder Code", icondata::LuFolderCode),
    project_icon_option!("folder-cog", "Folder Cog", icondata::LuFolderCog),
    project_icon_option!("folder-dot", "Folder Dot", icondata::LuFolderDot),
    project_icon_option!("folder-down", "Folder Down", icondata::LuFolderDown),
    project_icon_option!("folder-git", "Folder Git", icondata::LuFolderGit),
    project_icon_option!("folder-heart", "Folder Heart", icondata::LuFolderHeart),
    project_icon_option!("folder-input", "Folder Input", icondata::LuFolderInput),
    project_icon_option!("folder-kanban", "Folder Kanban", icondata::LuFolderKanban),
    project_icon_option!("folder-key", "Folder Key", icondata::LuFolderKey),
    project_icon_option!("folder-lock", "Folder Lock", icondata::LuFolderLock),
    project_icon_option!("folder-minus", "Folder Minus", icondata::LuFolderMinus),
    project_icon_option!("folder-open", "Folder Open", icondata::LuFolderOpen),
    project_icon_option!(
        "folder-open-dot",
        "Folder Open Dot",
        icondata::LuFolderOpenDot
    ),
    project_icon_option!("folder-output", "Folder Output", icondata::LuFolderOutput),
    project_icon_option!("folder-pen", "Folder Pen", icondata::LuFolderPen),
    project_icon_option!("folder-plus", "Folder Plus", icondata::LuFolderPlus),
    project_icon_option!("folder-root", "Folder Root", icondata::LuFolderRoot),
    project_icon_option!("folder-search", "Folder Search", icondata::LuFolderSearch),
    project_icon_option!(
        "folder-search-2",
        "Folder Search 2",
        icondata::LuFolderSearch2
    ),
    project_icon_option!(
        "folder-symlink",
        "Folder Symlink",
        icondata::LuFolderSymlink
    ),
    project_icon_option!("folder-sync", "Folder Sync", icondata::LuFolderSync),
    project_icon_option!("folder-tree", "Folder Tree", icondata::LuFolderTree),
    project_icon_option!("folder-up", "Folder Up", icondata::LuFolderUp),
    project_icon_option!("folder-x", "Folder X", icondata::LuFolderX),
    project_icon_option!("folders", "Folders", icondata::LuFolders),
    project_icon_option!("footprints", "Footprints", icondata::LuFootprints),
    project_icon_option!("forklift", "Forklift", icondata::LuForklift),
    project_icon_option!("forward", "Forward", icondata::LuForward),
    project_icon_option!("frame", "Frame", icondata::LuFrame),
    project_icon_option!("framer", "Framer", icondata::LuFramer),
    project_icon_option!("frown", "Frown", icondata::LuFrown),
    project_icon_option!("fuel", "Fuel", icondata::LuFuel),
    project_icon_option!("fullscreen", "Fullscreen", icondata::LuFullscreen),
    project_icon_option!("funnel", "Funnel", icondata::LuFunnel),
    project_icon_option!("funnel-plus", "Funnel Plus", icondata::LuFunnelPlus),
    project_icon_option!("funnel-x", "Funnel X", icondata::LuFunnelX),
    project_icon_option!(
        "gallery-horizontal",
        "Gallery Horizontal",
        icondata::LuGalleryHorizontal
    ),
    project_icon_option!(
        "gallery-horizontal-end",
        "Gallery Horizontal End",
        icondata::LuGalleryHorizontalEnd
    ),
    project_icon_option!(
        "gallery-thumbnails",
        "Gallery Thumbnails",
        icondata::LuGalleryThumbnails
    ),
    project_icon_option!(
        "gallery-vertical",
        "Gallery Vertical",
        icondata::LuGalleryVertical
    ),
    project_icon_option!(
        "gallery-vertical-end",
        "Gallery Vertical End",
        icondata::LuGalleryVerticalEnd
    ),
    project_icon_option!("gamepad", "Gamepad", icondata::LuGamepad),
    project_icon_option!("gamepad-2", "Gamepad 2", icondata::LuGamepad2),
    project_icon_option!("gauge", "Gauge", icondata::LuGauge),
    project_icon_option!("gavel", "Gavel", icondata::LuGavel),
    project_icon_option!("gem", "Gem", icondata::LuGem),
    project_icon_option!("ghost", "Ghost", icondata::LuGhost),
    project_icon_option!("gift", "Gift", icondata::LuGift),
    project_icon_option!(
        "git-branch-plus",
        "Git Branch Plus",
        icondata::LuGitBranchPlus
    ),
    project_icon_option!(
        "git-commit-horizontal",
        "Git Commit Horizontal",
        icondata::LuGitCommitHorizontal
    ),
    project_icon_option!(
        "git-commit-vertical",
        "Git Commit Vertical",
        icondata::LuGitCommitVertical
    ),
    project_icon_option!("git-compare", "Git Compare", icondata::LuGitCompare),
    project_icon_option!(
        "git-compare-arrows",
        "Git Compare Arrows",
        icondata::LuGitCompareArrows
    ),
    project_icon_option!("git-fork", "Git Fork", icondata::LuGitFork),
    project_icon_option!("git-graph", "Git Graph", icondata::LuGitGraph),
    project_icon_option!("git-merge", "Git Merge", icondata::LuGitMerge),
    project_icon_option!(
        "git-pull-request",
        "Git Pull Request",
        icondata::LuGitPullRequest
    ),
    project_icon_option!(
        "git-pull-request-arrow",
        "Git Pull Request Arrow",
        icondata::LuGitPullRequestArrow
    ),
    project_icon_option!(
        "git-pull-request-closed",
        "Git Pull Request Closed",
        icondata::LuGitPullRequestClosed
    ),
    project_icon_option!(
        "git-pull-request-create",
        "Git Pull Request Create",
        icondata::LuGitPullRequestCreate
    ),
    project_icon_option!(
        "git-pull-request-create-arrow",
        "Git Pull Request Create Arrow",
        icondata::LuGitPullRequestCreateArrow
    ),
    project_icon_option!(
        "git-pull-request-draft",
        "Git Pull Request Draft",
        icondata::LuGitPullRequestDraft
    ),
    project_icon_option!("github", "Github", icondata::LuGithub),
    project_icon_option!("gitlab", "Gitlab", icondata::LuGitlab),
    project_icon_option!("glass-water", "Glass Water", icondata::LuGlassWater),
    project_icon_option!("glasses", "Glasses", icondata::LuGlasses),
    project_icon_option!("globe", "Globe", icondata::LuGlobe),
    project_icon_option!("globe-lock", "Globe Lock", icondata::LuGlobeLock),
    project_icon_option!("goal", "Goal", icondata::LuGoal),
    project_icon_option!("gpu", "Gpu", icondata::LuGpu),
    project_icon_option!("grab", "Grab", icondata::LuGrab),
    project_icon_option!(
        "graduation-cap",
        "Graduation Cap",
        icondata::LuGraduationCap
    ),
    project_icon_option!("grape", "Grape", icondata::LuGrape),
    project_icon_option!("grid-2-x-2", "Grid 2 X 2", icondata::LuGrid2x2),
    project_icon_option!(
        "grid-2-x-2-check",
        "Grid 2 X 2 Check",
        icondata::LuGrid2x2Check
    ),
    project_icon_option!(
        "grid-2-x-2-plus",
        "Grid 2 X 2 Plus",
        icondata::LuGrid2x2Plus
    ),
    project_icon_option!("grid-2-x-2-x", "Grid 2 X 2 X", icondata::LuGrid2x2X),
    project_icon_option!("grid-3-x-2", "Grid 3 X 2", icondata::LuGrid3x2),
    project_icon_option!("grid-3-x-3", "Grid 3 X 3", icondata::LuGrid3x3),
    project_icon_option!("grip", "Grip", icondata::LuGrip),
    project_icon_option!(
        "grip-horizontal",
        "Grip Horizontal",
        icondata::LuGripHorizontal
    ),
    project_icon_option!("grip-vertical", "Grip Vertical", icondata::LuGripVertical),
    project_icon_option!("group", "Group", icondata::LuGroup),
    project_icon_option!("guitar", "Guitar", icondata::LuGuitar),
    project_icon_option!("ham", "Ham", icondata::LuHam),
    project_icon_option!("hamburger", "Hamburger", icondata::LuHamburger),
    project_icon_option!("hammer", "Hammer", icondata::LuHammer),
    project_icon_option!("hand", "Hand", icondata::LuHand),
    project_icon_option!("hand-coins", "Hand Coins", icondata::LuHandCoins),
    project_icon_option!("hand-heart", "Hand Heart", icondata::LuHandHeart),
    project_icon_option!("hand-helping", "Hand Helping", icondata::LuHandHelping),
    project_icon_option!("hand-metal", "Hand Metal", icondata::LuHandMetal),
    project_icon_option!("hand-platter", "Hand Platter", icondata::LuHandPlatter),
    project_icon_option!("handshake", "Handshake", icondata::LuHandshake),
    project_icon_option!("hard-drive", "Hard Drive", icondata::LuHardDrive),
    project_icon_option!(
        "hard-drive-download",
        "Hard Drive Download",
        icondata::LuHardDriveDownload
    ),
    project_icon_option!(
        "hard-drive-upload",
        "Hard Drive Upload",
        icondata::LuHardDriveUpload
    ),
    project_icon_option!("hard-hat", "Hard Hat", icondata::LuHardHat),
    project_icon_option!("hash", "Hash", icondata::LuHash),
    project_icon_option!("haze", "Haze", icondata::LuHaze),
    project_icon_option!("hdmi-port", "Hdmi Port", icondata::LuHdmiPort),
    project_icon_option!("heading", "Heading", icondata::LuHeading),
    project_icon_option!("heading-1", "Heading 1", icondata::LuHeading1),
    project_icon_option!("heading-2", "Heading 2", icondata::LuHeading2),
    project_icon_option!("heading-3", "Heading 3", icondata::LuHeading3),
    project_icon_option!("heading-4", "Heading 4", icondata::LuHeading4),
    project_icon_option!("heading-5", "Heading 5", icondata::LuHeading5),
    project_icon_option!("heading-6", "Heading 6", icondata::LuHeading6),
    project_icon_option!("headphone-off", "Headphone Off", icondata::LuHeadphoneOff),
    project_icon_option!("headphones", "Headphones", icondata::LuHeadphones),
    project_icon_option!("headset", "Headset", icondata::LuHeadset),
    project_icon_option!("heart", "Heart", icondata::LuHeart),
    project_icon_option!("heart-crack", "Heart Crack", icondata::LuHeartCrack),
    project_icon_option!(
        "heart-handshake",
        "Heart Handshake",
        icondata::LuHeartHandshake
    ),
    project_icon_option!("heart-minus", "Heart Minus", icondata::LuHeartMinus),
    project_icon_option!("heart-off", "Heart Off", icondata::LuHeartOff),
    project_icon_option!("heart-plus", "Heart Plus", icondata::LuHeartPlus),
    project_icon_option!("heart-pulse", "Heart Pulse", icondata::LuHeartPulse),
    project_icon_option!("heater", "Heater", icondata::LuHeater),
    project_icon_option!("hexagon", "Hexagon", icondata::LuHexagon),
    project_icon_option!("highlighter", "Highlighter", icondata::LuHighlighter),
    project_icon_option!("history", "History", icondata::LuHistory),
    project_icon_option!("hop", "Hop", icondata::LuHop),
    project_icon_option!("hop-off", "Hop Off", icondata::LuHopOff),
    project_icon_option!("hospital", "Hospital", icondata::LuHospital),
    project_icon_option!("hotel", "Hotel", icondata::LuHotel),
    project_icon_option!("hourglass", "Hourglass", icondata::LuHourglass),
    project_icon_option!("house", "House", icondata::LuHouse),
    project_icon_option!("house-plug", "House Plug", icondata::LuHousePlug),
    project_icon_option!("house-plus", "House Plus", icondata::LuHousePlus),
    project_icon_option!("house-wifi", "House Wifi", icondata::LuHouseWifi),
    project_icon_option!("ice-cream-bowl", "Ice Cream Bowl", icondata::LuIceCreamBowl),
    project_icon_option!("ice-cream-cone", "Ice Cream Cone", icondata::LuIceCreamCone),
    project_icon_option!("id-card", "Id Card", icondata::LuIdCard),
    project_icon_option!(
        "id-card-lanyard",
        "Id Card Lanyard",
        icondata::LuIdCardLanyard
    ),
    project_icon_option!("image", "Image", icondata::LuImage),
    project_icon_option!("image-down", "Image Down", icondata::LuImageDown),
    project_icon_option!("image-minus", "Image Minus", icondata::LuImageMinus),
    project_icon_option!("image-off", "Image Off", icondata::LuImageOff),
    project_icon_option!("image-play", "Image Play", icondata::LuImagePlay),
    project_icon_option!("image-plus", "Image Plus", icondata::LuImagePlus),
    project_icon_option!("image-up", "Image Up", icondata::LuImageUp),
    project_icon_option!("image-upscale", "Image Upscale", icondata::LuImageUpscale),
    project_icon_option!("images", "Images", icondata::LuImages),
    project_icon_option!("import", "Import", icondata::LuImport),
    project_icon_option!("inbox", "Inbox", icondata::LuInbox),
    project_icon_option!(
        "indent-decrease",
        "Indent Decrease",
        icondata::LuIndentDecrease
    ),
    project_icon_option!(
        "indent-increase",
        "Indent Increase",
        icondata::LuIndentIncrease
    ),
    project_icon_option!("indian-rupee", "Indian Rupee", icondata::LuIndianRupee),
    project_icon_option!("infinity", "Infinity", icondata::LuInfinity),
    project_icon_option!("info", "Info", icondata::LuInfo),
    project_icon_option!(
        "inspection-panel",
        "Inspection Panel",
        icondata::LuInspectionPanel
    ),
    project_icon_option!("instagram", "Instagram", icondata::LuInstagram),
    project_icon_option!("italic", "Italic", icondata::LuItalic),
    project_icon_option!("iteration-ccw", "Iteration Ccw", icondata::LuIterationCcw),
    project_icon_option!("iteration-cw", "Iteration Cw", icondata::LuIterationCw),
    project_icon_option!("japanese-yen", "Japanese Yen", icondata::LuJapaneseYen),
    project_icon_option!("joystick", "Joystick", icondata::LuJoystick),
    project_icon_option!("kanban", "Kanban", icondata::LuKanban),
    project_icon_option!("key", "Key", icondata::LuKey),
    project_icon_option!("key-round", "Key Round", icondata::LuKeyRound),
    project_icon_option!("key-square", "Key Square", icondata::LuKeySquare),
    project_icon_option!("keyboard", "Keyboard", icondata::LuKeyboard),
    project_icon_option!(
        "keyboard-music",
        "Keyboard Music",
        icondata::LuKeyboardMusic
    ),
    project_icon_option!("keyboard-off", "Keyboard Off", icondata::LuKeyboardOff),
    project_icon_option!("lamp", "Lamp", icondata::LuLamp),
    project_icon_option!("lamp-ceiling", "Lamp Ceiling", icondata::LuLampCeiling),
    project_icon_option!("lamp-desk", "Lamp Desk", icondata::LuLampDesk),
    project_icon_option!("lamp-floor", "Lamp Floor", icondata::LuLampFloor),
    project_icon_option!("lamp-wall-down", "Lamp Wall Down", icondata::LuLampWallDown),
    project_icon_option!("lamp-wall-up", "Lamp Wall Up", icondata::LuLampWallUp),
    project_icon_option!("land-plot", "Land Plot", icondata::LuLandPlot),
    project_icon_option!("landmark", "Landmark", icondata::LuLandmark),
    project_icon_option!("languages", "Languages", icondata::LuLanguages),
    project_icon_option!("laptop", "Laptop", icondata::LuLaptop),
    project_icon_option!(
        "laptop-minimal",
        "Laptop Minimal",
        icondata::LuLaptopMinimal
    ),
    project_icon_option!(
        "laptop-minimal-check",
        "Laptop Minimal Check",
        icondata::LuLaptopMinimalCheck
    ),
    project_icon_option!("lasso", "Lasso", icondata::LuLasso),
    project_icon_option!("lasso-select", "Lasso Select", icondata::LuLassoSelect),
    project_icon_option!("laugh", "Laugh", icondata::LuLaugh),
    project_icon_option!("layers", "Layers", icondata::LuLayers),
    project_icon_option!("layers-2", "Layers 2", icondata::LuLayers2),
    project_icon_option!(
        "layout-dashboard",
        "Layout Dashboard",
        icondata::LuLayoutDashboard
    ),
    project_icon_option!("layout-grid", "Layout Grid", icondata::LuLayoutGrid),
    project_icon_option!("layout-list", "Layout List", icondata::LuLayoutList),
    project_icon_option!(
        "layout-panel-left",
        "Layout Panel Left",
        icondata::LuLayoutPanelLeft
    ),
    project_icon_option!(
        "layout-panel-top",
        "Layout Panel Top",
        icondata::LuLayoutPanelTop
    ),
    project_icon_option!(
        "layout-template",
        "Layout Template",
        icondata::LuLayoutTemplate
    ),
    project_icon_option!("leaf", "Leaf", icondata::LuLeaf),
    project_icon_option!("leafy-green", "Leafy Green", icondata::LuLeafyGreen),
    project_icon_option!("lectern", "Lectern", icondata::LuLectern),
    project_icon_option!("letter-text", "Letter Text", icondata::LuLetterText),
    project_icon_option!("library", "Library", icondata::LuLibrary),
    project_icon_option!("library-big", "Library Big", icondata::LuLibraryBig),
    project_icon_option!("life-buoy", "Life Buoy", icondata::LuLifeBuoy),
    project_icon_option!("ligature", "Ligature", icondata::LuLigature),
    project_icon_option!("lightbulb", "Lightbulb", icondata::LuLightbulb),
    project_icon_option!("lightbulb-off", "Lightbulb Off", icondata::LuLightbulbOff),
    project_icon_option!("link", "Link", icondata::LuLink),
    project_icon_option!("link-2", "Link 2", icondata::LuLink2),
    project_icon_option!("link-2-off", "Link 2 Off", icondata::LuLink2Off),
    project_icon_option!("linkedin", "Linkedin", icondata::LuLinkedin),
    project_icon_option!("list", "List", icondata::LuList),
    project_icon_option!("list-check", "List Check", icondata::LuListCheck),
    project_icon_option!("list-checks", "List Checks", icondata::LuListChecks),
    project_icon_option!("list-collapse", "List Collapse", icondata::LuListCollapse),
    project_icon_option!("list-end", "List End", icondata::LuListEnd),
    project_icon_option!("list-filter", "List Filter", icondata::LuListFilter),
    project_icon_option!(
        "list-filter-plus",
        "List Filter Plus",
        icondata::LuListFilterPlus
    ),
    project_icon_option!("list-minus", "List Minus", icondata::LuListMinus),
    project_icon_option!("list-music", "List Music", icondata::LuListMusic),
    project_icon_option!("list-ordered", "List Ordered", icondata::LuListOrdered),
    project_icon_option!("list-plus", "List Plus", icondata::LuListPlus),
    project_icon_option!("list-restart", "List Restart", icondata::LuListRestart),
    project_icon_option!("list-start", "List Start", icondata::LuListStart),
    project_icon_option!("list-todo", "List Todo", icondata::LuListTodo),
    project_icon_option!("list-tree", "List Tree", icondata::LuListTree),
    project_icon_option!("list-video", "List Video", icondata::LuListVideo),
    project_icon_option!("list-x", "List X", icondata::LuListX),
    project_icon_option!("loader", "Loader", icondata::LuLoader),
    project_icon_option!("loader-circle", "Loader Circle", icondata::LuLoaderCircle),
    project_icon_option!(
        "loader-pinwheel",
        "Loader Pinwheel",
        icondata::LuLoaderPinwheel
    ),
    project_icon_option!("locate", "Locate", icondata::LuLocate),
    project_icon_option!("locate-fixed", "Locate Fixed", icondata::LuLocateFixed),
    project_icon_option!("locate-off", "Locate Off", icondata::LuLocateOff),
    project_icon_option!("location-edit", "Location Edit", icondata::LuLocationEdit),
    project_icon_option!("lock", "Lock", icondata::LuLock),
    project_icon_option!("lock-keyhole", "Lock Keyhole", icondata::LuLockKeyhole),
    project_icon_option!(
        "lock-keyhole-open",
        "Lock Keyhole Open",
        icondata::LuLockKeyholeOpen
    ),
    project_icon_option!("lock-open", "Lock Open", icondata::LuLockOpen),
    project_icon_option!("log-in", "Log In", icondata::LuLogIn),
    project_icon_option!("log-out", "Log Out", icondata::LuLogOut),
    project_icon_option!("logs", "Logs", icondata::LuLogs),
    project_icon_option!("lollipop", "Lollipop", icondata::LuLollipop),
    project_icon_option!("luggage", "Luggage", icondata::LuLuggage),
    project_icon_option!("magnet", "Magnet", icondata::LuMagnet),
    project_icon_option!("mail", "Mail", icondata::LuMail),
    project_icon_option!("mail-check", "Mail Check", icondata::LuMailCheck),
    project_icon_option!("mail-minus", "Mail Minus", icondata::LuMailMinus),
    project_icon_option!("mail-open", "Mail Open", icondata::LuMailOpen),
    project_icon_option!("mail-plus", "Mail Plus", icondata::LuMailPlus),
    project_icon_option!("mail-question", "Mail Question", icondata::LuMailQuestion),
    project_icon_option!("mail-search", "Mail Search", icondata::LuMailSearch),
    project_icon_option!("mail-warning", "Mail Warning", icondata::LuMailWarning),
    project_icon_option!("mail-x", "Mail X", icondata::LuMailX),
    project_icon_option!("mailbox", "Mailbox", icondata::LuMailbox),
    project_icon_option!("mails", "Mails", icondata::LuMails),
    project_icon_option!("map", "Map", icondata::LuMap),
    project_icon_option!("map-pin", "Map Pin", icondata::LuMapPin),
    project_icon_option!("map-pin-check", "Map Pin Check", icondata::LuMapPinCheck),
    project_icon_option!(
        "map-pin-check-inside",
        "Map Pin Check Inside",
        icondata::LuMapPinCheckInside
    ),
    project_icon_option!("map-pin-house", "Map Pin House", icondata::LuMapPinHouse),
    project_icon_option!("map-pin-minus", "Map Pin Minus", icondata::LuMapPinMinus),
    project_icon_option!(
        "map-pin-minus-inside",
        "Map Pin Minus Inside",
        icondata::LuMapPinMinusInside
    ),
    project_icon_option!("map-pin-off", "Map Pin Off", icondata::LuMapPinOff),
    project_icon_option!("map-pin-plus", "Map Pin Plus", icondata::LuMapPinPlus),
    project_icon_option!(
        "map-pin-plus-inside",
        "Map Pin Plus Inside",
        icondata::LuMapPinPlusInside
    ),
    project_icon_option!("map-pin-x", "Map Pin X", icondata::LuMapPinX),
    project_icon_option!(
        "map-pin-x-inside",
        "Map Pin X Inside",
        icondata::LuMapPinXInside
    ),
    project_icon_option!("map-pinned", "Map Pinned", icondata::LuMapPinned),
    project_icon_option!("map-plus", "Map Plus", icondata::LuMapPlus),
    project_icon_option!("mars", "Mars", icondata::LuMars),
    project_icon_option!("mars-stroke", "Mars Stroke", icondata::LuMarsStroke),
    project_icon_option!("martini", "Martini", icondata::LuMartini),
    project_icon_option!("maximize", "Maximize", icondata::LuMaximize),
    project_icon_option!("maximize-2", "Maximize 2", icondata::LuMaximize2),
    project_icon_option!("medal", "Medal", icondata::LuMedal),
    project_icon_option!("megaphone", "Megaphone", icondata::LuMegaphone),
    project_icon_option!("megaphone-off", "Megaphone Off", icondata::LuMegaphoneOff),
    project_icon_option!("meh", "Meh", icondata::LuMeh),
    project_icon_option!("memory-stick", "Memory Stick", icondata::LuMemoryStick),
    project_icon_option!("menu", "Menu", icondata::LuMenu),
    project_icon_option!("merge", "Merge", icondata::LuMerge),
    project_icon_option!(
        "message-circle",
        "Message Circle",
        icondata::LuMessageCircle
    ),
    project_icon_option!(
        "message-circle-code",
        "Message Circle Code",
        icondata::LuMessageCircleCode
    ),
    project_icon_option!(
        "message-circle-dashed",
        "Message Circle Dashed",
        icondata::LuMessageCircleDashed
    ),
    project_icon_option!(
        "message-circle-heart",
        "Message Circle Heart",
        icondata::LuMessageCircleHeart
    ),
    project_icon_option!(
        "message-circle-more",
        "Message Circle More",
        icondata::LuMessageCircleMore
    ),
    project_icon_option!(
        "message-circle-off",
        "Message Circle Off",
        icondata::LuMessageCircleOff
    ),
    project_icon_option!(
        "message-circle-plus",
        "Message Circle Plus",
        icondata::LuMessageCirclePlus
    ),
    project_icon_option!(
        "message-circle-question",
        "Message Circle Question",
        icondata::LuMessageCircleQuestion
    ),
    project_icon_option!(
        "message-circle-reply",
        "Message Circle Reply",
        icondata::LuMessageCircleReply
    ),
    project_icon_option!(
        "message-circle-warning",
        "Message Circle Warning",
        icondata::LuMessageCircleWarning
    ),
    project_icon_option!(
        "message-circle-x",
        "Message Circle X",
        icondata::LuMessageCircleX
    ),
    project_icon_option!(
        "message-square",
        "Message Square",
        icondata::LuMessageSquare
    ),
    project_icon_option!(
        "message-square-code",
        "Message Square Code",
        icondata::LuMessageSquareCode
    ),
    project_icon_option!(
        "message-square-dashed",
        "Message Square Dashed",
        icondata::LuMessageSquareDashed
    ),
    project_icon_option!(
        "message-square-diff",
        "Message Square Diff",
        icondata::LuMessageSquareDiff
    ),
    project_icon_option!(
        "message-square-dot",
        "Message Square Dot",
        icondata::LuMessageSquareDot
    ),
    project_icon_option!(
        "message-square-heart",
        "Message Square Heart",
        icondata::LuMessageSquareHeart
    ),
    project_icon_option!(
        "message-square-lock",
        "Message Square Lock",
        icondata::LuMessageSquareLock
    ),
    project_icon_option!(
        "message-square-more",
        "Message Square More",
        icondata::LuMessageSquareMore
    ),
    project_icon_option!(
        "message-square-off",
        "Message Square Off",
        icondata::LuMessageSquareOff
    ),
    project_icon_option!(
        "message-square-plus",
        "Message Square Plus",
        icondata::LuMessageSquarePlus
    ),
    project_icon_option!(
        "message-square-quote",
        "Message Square Quote",
        icondata::LuMessageSquareQuote
    ),
    project_icon_option!(
        "message-square-reply",
        "Message Square Reply",
        icondata::LuMessageSquareReply
    ),
    project_icon_option!(
        "message-square-share",
        "Message Square Share",
        icondata::LuMessageSquareShare
    ),
    project_icon_option!(
        "message-square-text",
        "Message Square Text",
        icondata::LuMessageSquareText
    ),
    project_icon_option!(
        "message-square-warning",
        "Message Square Warning",
        icondata::LuMessageSquareWarning
    ),
    project_icon_option!(
        "message-square-x",
        "Message Square X",
        icondata::LuMessageSquareX
    ),
    project_icon_option!(
        "messages-square",
        "Messages Square",
        icondata::LuMessagesSquare
    ),
    project_icon_option!("mic", "Mic", icondata::LuMic),
    project_icon_option!("mic-off", "Mic Off", icondata::LuMicOff),
    project_icon_option!("mic-vocal", "Mic Vocal", icondata::LuMicVocal),
    project_icon_option!("microchip", "Microchip", icondata::LuMicrochip),
    project_icon_option!("microscope", "Microscope", icondata::LuMicroscope),
    project_icon_option!("microwave", "Microwave", icondata::LuMicrowave),
    project_icon_option!("milestone", "Milestone", icondata::LuMilestone),
    project_icon_option!("milk", "Milk", icondata::LuMilk),
    project_icon_option!("milk-off", "Milk Off", icondata::LuMilkOff),
    project_icon_option!("minimize", "Minimize", icondata::LuMinimize),
    project_icon_option!("minimize-2", "Minimize 2", icondata::LuMinimize2),
    project_icon_option!("minus", "Minus", icondata::LuMinus),
    project_icon_option!("monitor", "Monitor", icondata::LuMonitor),
    project_icon_option!("monitor-check", "Monitor Check", icondata::LuMonitorCheck),
    project_icon_option!("monitor-cog", "Monitor Cog", icondata::LuMonitorCog),
    project_icon_option!("monitor-dot", "Monitor Dot", icondata::LuMonitorDot),
    project_icon_option!("monitor-down", "Monitor Down", icondata::LuMonitorDown),
    project_icon_option!("monitor-off", "Monitor Off", icondata::LuMonitorOff),
    project_icon_option!("monitor-pause", "Monitor Pause", icondata::LuMonitorPause),
    project_icon_option!("monitor-play", "Monitor Play", icondata::LuMonitorPlay),
    project_icon_option!(
        "monitor-smartphone",
        "Monitor Smartphone",
        icondata::LuMonitorSmartphone
    ),
    project_icon_option!(
        "monitor-speaker",
        "Monitor Speaker",
        icondata::LuMonitorSpeaker
    ),
    project_icon_option!("monitor-stop", "Monitor Stop", icondata::LuMonitorStop),
    project_icon_option!("monitor-up", "Monitor Up", icondata::LuMonitorUp),
    project_icon_option!("monitor-x", "Monitor X", icondata::LuMonitorX),
    project_icon_option!("moon", "Moon", icondata::LuMoon),
    project_icon_option!("moon-star", "Moon Star", icondata::LuMoonStar),
    project_icon_option!("mountain", "Mountain", icondata::LuMountain),
    project_icon_option!("mountain-snow", "Mountain Snow", icondata::LuMountainSnow),
    project_icon_option!("mouse", "Mouse", icondata::LuMouse),
    project_icon_option!("mouse-off", "Mouse Off", icondata::LuMouseOff),
    project_icon_option!("mouse-pointer", "Mouse Pointer", icondata::LuMousePointer),
    project_icon_option!(
        "mouse-pointer-2",
        "Mouse Pointer 2",
        icondata::LuMousePointer2
    ),
    project_icon_option!(
        "mouse-pointer-ban",
        "Mouse Pointer Ban",
        icondata::LuMousePointerBan
    ),
    project_icon_option!(
        "mouse-pointer-click",
        "Mouse Pointer Click",
        icondata::LuMousePointerClick
    ),
    project_icon_option!("move", "Move", icondata::LuMove),
    project_icon_option!("move-3-d", "Move 3 D", icondata::LuMove3d),
    project_icon_option!("move-diagonal", "Move Diagonal", icondata::LuMoveDiagonal),
    project_icon_option!(
        "move-diagonal-2",
        "Move Diagonal 2",
        icondata::LuMoveDiagonal2
    ),
    project_icon_option!("move-down", "Move Down", icondata::LuMoveDown),
    project_icon_option!("move-down-left", "Move Down Left", icondata::LuMoveDownLeft),
    project_icon_option!(
        "move-down-right",
        "Move Down Right",
        icondata::LuMoveDownRight
    ),
    project_icon_option!(
        "move-horizontal",
        "Move Horizontal",
        icondata::LuMoveHorizontal
    ),
    project_icon_option!("move-left", "Move Left", icondata::LuMoveLeft),
    project_icon_option!("move-right", "Move Right", icondata::LuMoveRight),
    project_icon_option!("move-up", "Move Up", icondata::LuMoveUp),
    project_icon_option!("move-up-left", "Move Up Left", icondata::LuMoveUpLeft),
    project_icon_option!("move-up-right", "Move Up Right", icondata::LuMoveUpRight),
    project_icon_option!("move-vertical", "Move Vertical", icondata::LuMoveVertical),
    project_icon_option!("music", "Music", icondata::LuMusic),
    project_icon_option!("music-2", "Music 2", icondata::LuMusic2),
    project_icon_option!("music-3", "Music 3", icondata::LuMusic3),
    project_icon_option!("music-4", "Music 4", icondata::LuMusic4),
    project_icon_option!("navigation", "Navigation", icondata::LuNavigation),
    project_icon_option!("navigation-2", "Navigation 2", icondata::LuNavigation2),
    project_icon_option!(
        "navigation-2-off",
        "Navigation 2 Off",
        icondata::LuNavigation2Off
    ),
    project_icon_option!(
        "navigation-off",
        "Navigation Off",
        icondata::LuNavigationOff
    ),
    project_icon_option!("network", "Network", icondata::LuNetwork),
    project_icon_option!("newspaper", "Newspaper", icondata::LuNewspaper),
    project_icon_option!("nfc", "Nfc", icondata::LuNfc),
    project_icon_option!("non-binary", "Non Binary", icondata::LuNonBinary),
    project_icon_option!("notebook", "Notebook", icondata::LuNotebook),
    project_icon_option!("notebook-pen", "Notebook Pen", icondata::LuNotebookPen),
    project_icon_option!("notebook-tabs", "Notebook Tabs", icondata::LuNotebookTabs),
    project_icon_option!("notebook-text", "Notebook Text", icondata::LuNotebookText),
    project_icon_option!("notepad-text", "Notepad Text", icondata::LuNotepadText),
    project_icon_option!(
        "notepad-text-dashed",
        "Notepad Text Dashed",
        icondata::LuNotepadTextDashed
    ),
    project_icon_option!("nut", "Nut", icondata::LuNut),
    project_icon_option!("nut-off", "Nut Off", icondata::LuNutOff),
    project_icon_option!("octagon", "Octagon", icondata::LuOctagon),
    project_icon_option!("octagon-alert", "Octagon Alert", icondata::LuOctagonAlert),
    project_icon_option!("octagon-minus", "Octagon Minus", icondata::LuOctagonMinus),
    project_icon_option!("octagon-pause", "Octagon Pause", icondata::LuOctagonPause),
    project_icon_option!("octagon-x", "Octagon X", icondata::LuOctagonX),
    project_icon_option!("omega", "Omega", icondata::LuOmega),
    project_icon_option!("option", "Option", icondata::LuOption),
    project_icon_option!("orbit", "Orbit", icondata::LuOrbit),
    project_icon_option!("origami", "Origami", icondata::LuOrigami),
    project_icon_option!("package-2", "Package 2", icondata::LuPackage2),
    project_icon_option!("package-check", "Package Check", icondata::LuPackageCheck),
    project_icon_option!("package-minus", "Package Minus", icondata::LuPackageMinus),
    project_icon_option!("package-open", "Package Open", icondata::LuPackageOpen),
    project_icon_option!("package-plus", "Package Plus", icondata::LuPackagePlus),
    project_icon_option!(
        "package-search",
        "Package Search",
        icondata::LuPackageSearch
    ),
    project_icon_option!("package-x", "Package X", icondata::LuPackageX),
    project_icon_option!("paint-bucket", "Paint Bucket", icondata::LuPaintBucket),
    project_icon_option!("paint-roller", "Paint Roller", icondata::LuPaintRoller),
    project_icon_option!("paintbrush", "Paintbrush", icondata::LuPaintbrush),
    project_icon_option!(
        "paintbrush-vertical",
        "Paintbrush Vertical",
        icondata::LuPaintbrushVertical
    ),
    project_icon_option!("palette", "Palette", icondata::LuPalette),
    project_icon_option!("panda", "Panda", icondata::LuPanda),
    project_icon_option!("panel-bottom", "Panel Bottom", icondata::LuPanelBottom),
    project_icon_option!(
        "panel-bottom-close",
        "Panel Bottom Close",
        icondata::LuPanelBottomClose
    ),
    project_icon_option!(
        "panel-bottom-dashed",
        "Panel Bottom Dashed",
        icondata::LuPanelBottomDashed
    ),
    project_icon_option!(
        "panel-bottom-open",
        "Panel Bottom Open",
        icondata::LuPanelBottomOpen
    ),
    project_icon_option!("panel-left", "Panel Left", icondata::LuPanelLeft),
    project_icon_option!(
        "panel-left-close",
        "Panel Left Close",
        icondata::LuPanelLeftClose
    ),
    project_icon_option!(
        "panel-left-dashed",
        "Panel Left Dashed",
        icondata::LuPanelLeftDashed
    ),
    project_icon_option!(
        "panel-left-open",
        "Panel Left Open",
        icondata::LuPanelLeftOpen
    ),
    project_icon_option!("panel-right", "Panel Right", icondata::LuPanelRight),
    project_icon_option!(
        "panel-right-close",
        "Panel Right Close",
        icondata::LuPanelRightClose
    ),
    project_icon_option!(
        "panel-right-dashed",
        "Panel Right Dashed",
        icondata::LuPanelRightDashed
    ),
    project_icon_option!(
        "panel-right-open",
        "Panel Right Open",
        icondata::LuPanelRightOpen
    ),
    project_icon_option!("panel-top", "Panel Top", icondata::LuPanelTop),
    project_icon_option!(
        "panel-top-close",
        "Panel Top Close",
        icondata::LuPanelTopClose
    ),
    project_icon_option!(
        "panel-top-dashed",
        "Panel Top Dashed",
        icondata::LuPanelTopDashed
    ),
    project_icon_option!("panel-top-open", "Panel Top Open", icondata::LuPanelTopOpen),
    project_icon_option!(
        "panels-left-bottom",
        "Panels Left Bottom",
        icondata::LuPanelsLeftBottom
    ),
    project_icon_option!(
        "panels-right-bottom",
        "Panels Right Bottom",
        icondata::LuPanelsRightBottom
    ),
    project_icon_option!(
        "panels-top-left",
        "Panels Top Left",
        icondata::LuPanelsTopLeft
    ),
    project_icon_option!("paperclip", "Paperclip", icondata::LuPaperclip),
    project_icon_option!("parentheses", "Parentheses", icondata::LuParentheses),
    project_icon_option!("parking-meter", "Parking Meter", icondata::LuParkingMeter),
    project_icon_option!("party-popper", "Party Popper", icondata::LuPartyPopper),
    project_icon_option!("pause", "Pause", icondata::LuPause),
    project_icon_option!("paw-print", "Paw Print", icondata::LuPawPrint),
    project_icon_option!("pc-case", "Pc Case", icondata::LuPcCase),
    project_icon_option!("pen", "Pen", icondata::LuPen),
    project_icon_option!("pen-line", "Pen Line", icondata::LuPenLine),
    project_icon_option!("pen-off", "Pen Off", icondata::LuPenOff),
    project_icon_option!("pen-tool", "Pen Tool", icondata::LuPenTool),
    project_icon_option!("pencil", "Pencil", icondata::LuPencil),
    project_icon_option!("pencil-line", "Pencil Line", icondata::LuPencilLine),
    project_icon_option!("pencil-off", "Pencil Off", icondata::LuPencilOff),
    project_icon_option!("pencil-ruler", "Pencil Ruler", icondata::LuPencilRuler),
    project_icon_option!("pentagon", "Pentagon", icondata::LuPentagon),
    project_icon_option!("percent", "Percent", icondata::LuPercent),
    project_icon_option!(
        "person-standing",
        "Person Standing",
        icondata::LuPersonStanding
    ),
    project_icon_option!(
        "philippine-peso",
        "Philippine Peso",
        icondata::LuPhilippinePeso
    ),
    project_icon_option!("phone", "Phone", icondata::LuPhone),
    project_icon_option!("phone-call", "Phone Call", icondata::LuPhoneCall),
    project_icon_option!(
        "phone-forwarded",
        "Phone Forwarded",
        icondata::LuPhoneForwarded
    ),
    project_icon_option!(
        "phone-incoming",
        "Phone Incoming",
        icondata::LuPhoneIncoming
    ),
    project_icon_option!("phone-missed", "Phone Missed", icondata::LuPhoneMissed),
    project_icon_option!("phone-off", "Phone Off", icondata::LuPhoneOff),
    project_icon_option!(
        "phone-outgoing",
        "Phone Outgoing",
        icondata::LuPhoneOutgoing
    ),
    project_icon_option!("pi", "Pi", icondata::LuPi),
    project_icon_option!("piano", "Piano", icondata::LuPiano),
    project_icon_option!("pickaxe", "Pickaxe", icondata::LuPickaxe),
    project_icon_option!(
        "picture-in-picture",
        "Picture In Picture",
        icondata::LuPictureInPicture
    ),
    project_icon_option!(
        "picture-in-picture-2",
        "Picture In Picture 2",
        icondata::LuPictureInPicture2
    ),
    project_icon_option!("piggy-bank", "Piggy Bank", icondata::LuPiggyBank),
    project_icon_option!("pilcrow", "Pilcrow", icondata::LuPilcrow),
    project_icon_option!("pilcrow-left", "Pilcrow Left", icondata::LuPilcrowLeft),
    project_icon_option!("pilcrow-right", "Pilcrow Right", icondata::LuPilcrowRight),
    project_icon_option!("pill", "Pill", icondata::LuPill),
    project_icon_option!("pill-bottle", "Pill Bottle", icondata::LuPillBottle),
    project_icon_option!("pin", "Pin", icondata::LuPin),
    project_icon_option!("pin-off", "Pin Off", icondata::LuPinOff),
    project_icon_option!("pipette", "Pipette", icondata::LuPipette),
    project_icon_option!("pizza", "Pizza", icondata::LuPizza),
    project_icon_option!("plane", "Plane", icondata::LuPlane),
    project_icon_option!("plane-landing", "Plane Landing", icondata::LuPlaneLanding),
    project_icon_option!("plane-takeoff", "Plane Takeoff", icondata::LuPlaneTakeoff),
    project_icon_option!("play", "Play", icondata::LuPlay),
    project_icon_option!("plug", "Plug", icondata::LuPlug),
    project_icon_option!("plug-2", "Plug 2", icondata::LuPlug2),
    project_icon_option!("plug-zap", "Plug Zap", icondata::LuPlugZap),
    project_icon_option!("plus", "Plus", icondata::LuPlus),
    project_icon_option!("pocket", "Pocket", icondata::LuPocket),
    project_icon_option!("pocket-knife", "Pocket Knife", icondata::LuPocketKnife),
    project_icon_option!("podcast", "Podcast", icondata::LuPodcast),
    project_icon_option!("pointer", "Pointer", icondata::LuPointer),
    project_icon_option!("pointer-off", "Pointer Off", icondata::LuPointerOff),
    project_icon_option!("popcorn", "Popcorn", icondata::LuPopcorn),
    project_icon_option!("popsicle", "Popsicle", icondata::LuPopsicle),
    project_icon_option!(
        "pound-sterling",
        "Pound Sterling",
        icondata::LuPoundSterling
    ),
    project_icon_option!("power", "Power", icondata::LuPower),
    project_icon_option!("power-off", "Power Off", icondata::LuPowerOff),
    project_icon_option!("presentation", "Presentation", icondata::LuPresentation),
    project_icon_option!("printer", "Printer", icondata::LuPrinter),
    project_icon_option!("printer-check", "Printer Check", icondata::LuPrinterCheck),
    project_icon_option!("projector", "Projector", icondata::LuProjector),
    project_icon_option!("proportions", "Proportions", icondata::LuProportions),
    project_icon_option!("puzzle", "Puzzle", icondata::LuPuzzle),
    project_icon_option!("pyramid", "Pyramid", icondata::LuPyramid),
    project_icon_option!("qr-code", "Qr Code", icondata::LuQrCode),
    project_icon_option!("quote", "Quote", icondata::LuQuote),
    project_icon_option!("rabbit", "Rabbit", icondata::LuRabbit),
    project_icon_option!("radar", "Radar", icondata::LuRadar),
    project_icon_option!("radiation", "Radiation", icondata::LuRadiation),
    project_icon_option!("radical", "Radical", icondata::LuRadical),
    project_icon_option!("radio", "Radio", icondata::LuRadio),
    project_icon_option!(
        "radio-receiver",
        "Radio Receiver",
        icondata::LuRadioReceiver
    ),
    project_icon_option!("radio-tower", "Radio Tower", icondata::LuRadioTower),
    project_icon_option!("radius", "Radius", icondata::LuRadius),
    project_icon_option!("rail-symbol", "Rail Symbol", icondata::LuRailSymbol),
    project_icon_option!("rainbow", "Rainbow", icondata::LuRainbow),
    project_icon_option!("rat", "Rat", icondata::LuRat),
    project_icon_option!("ratio", "Ratio", icondata::LuRatio),
    project_icon_option!("receipt", "Receipt", icondata::LuReceipt),
    project_icon_option!("receipt-cent", "Receipt Cent", icondata::LuReceiptCent),
    project_icon_option!("receipt-euro", "Receipt Euro", icondata::LuReceiptEuro),
    project_icon_option!(
        "receipt-indian-rupee",
        "Receipt Indian Rupee",
        icondata::LuReceiptIndianRupee
    ),
    project_icon_option!(
        "receipt-japanese-yen",
        "Receipt Japanese Yen",
        icondata::LuReceiptJapaneseYen
    ),
    project_icon_option!(
        "receipt-pound-sterling",
        "Receipt Pound Sterling",
        icondata::LuReceiptPoundSterling
    ),
    project_icon_option!(
        "receipt-russian-ruble",
        "Receipt Russian Ruble",
        icondata::LuReceiptRussianRuble
    ),
    project_icon_option!(
        "receipt-swiss-franc",
        "Receipt Swiss Franc",
        icondata::LuReceiptSwissFranc
    ),
    project_icon_option!("receipt-text", "Receipt Text", icondata::LuReceiptText),
    project_icon_option!(
        "rectangle-ellipsis",
        "Rectangle Ellipsis",
        icondata::LuRectangleEllipsis
    ),
    project_icon_option!(
        "rectangle-goggles",
        "Rectangle Goggles",
        icondata::LuRectangleGoggles
    ),
    project_icon_option!(
        "rectangle-horizontal",
        "Rectangle Horizontal",
        icondata::LuRectangleHorizontal
    ),
    project_icon_option!(
        "rectangle-vertical",
        "Rectangle Vertical",
        icondata::LuRectangleVertical
    ),
    project_icon_option!("recycle", "Recycle", icondata::LuRecycle),
    project_icon_option!("redo", "Redo", icondata::LuRedo),
    project_icon_option!("redo-2", "Redo 2", icondata::LuRedo2),
    project_icon_option!("redo-dot", "Redo Dot", icondata::LuRedoDot),
    project_icon_option!("refresh-ccw", "Refresh Ccw", icondata::LuRefreshCcw),
    project_icon_option!(
        "refresh-ccw-dot",
        "Refresh Ccw Dot",
        icondata::LuRefreshCcwDot
    ),
    project_icon_option!("refresh-cw", "Refresh Cw", icondata::LuRefreshCw),
    project_icon_option!("refresh-cw-off", "Refresh Cw Off", icondata::LuRefreshCwOff),
    project_icon_option!("refrigerator", "Refrigerator", icondata::LuRefrigerator),
    project_icon_option!("regex", "Regex", icondata::LuRegex),
    project_icon_option!(
        "remove-formatting",
        "Remove Formatting",
        icondata::LuRemoveFormatting
    ),
    project_icon_option!("repeat", "Repeat", icondata::LuRepeat),
    project_icon_option!("repeat-1", "Repeat 1", icondata::LuRepeat1),
    project_icon_option!("repeat-2", "Repeat 2", icondata::LuRepeat2),
    project_icon_option!("replace", "Replace", icondata::LuReplace),
    project_icon_option!("replace-all", "Replace All", icondata::LuReplaceAll),
    project_icon_option!("reply", "Reply", icondata::LuReply),
    project_icon_option!("reply-all", "Reply All", icondata::LuReplyAll),
    project_icon_option!("rewind", "Rewind", icondata::LuRewind),
    project_icon_option!("ribbon", "Ribbon", icondata::LuRibbon),
    project_icon_option!("rocking-chair", "Rocking Chair", icondata::LuRockingChair),
    project_icon_option!(
        "roller-coaster",
        "Roller Coaster",
        icondata::LuRollerCoaster
    ),
    project_icon_option!("rotate-3-d", "Rotate 3 D", icondata::LuRotate3d),
    project_icon_option!("rotate-ccw", "Rotate Ccw", icondata::LuRotateCcw),
    project_icon_option!("rotate-ccw-key", "Rotate Ccw Key", icondata::LuRotateCcwKey),
    project_icon_option!(
        "rotate-ccw-square",
        "Rotate Ccw Square",
        icondata::LuRotateCcwSquare
    ),
    project_icon_option!("rotate-cw", "Rotate Cw", icondata::LuRotateCw),
    project_icon_option!(
        "rotate-cw-square",
        "Rotate Cw Square",
        icondata::LuRotateCwSquare
    ),
    project_icon_option!("route", "Route", icondata::LuRoute),
    project_icon_option!("route-off", "Route Off", icondata::LuRouteOff),
    project_icon_option!("router", "Router", icondata::LuRouter),
    project_icon_option!("rows-2", "Rows 2", icondata::LuRows2),
    project_icon_option!("rows-3", "Rows 3", icondata::LuRows3),
    project_icon_option!("rows-4", "Rows 4", icondata::LuRows4),
    project_icon_option!("rss", "Rss", icondata::LuRss),
    project_icon_option!("ruler", "Ruler", icondata::LuRuler),
    project_icon_option!(
        "ruler-dimension-line",
        "Ruler Dimension Line",
        icondata::LuRulerDimensionLine
    ),
    project_icon_option!("russian-ruble", "Russian Ruble", icondata::LuRussianRuble),
    project_icon_option!("sailboat", "Sailboat", icondata::LuSailboat),
    project_icon_option!("salad", "Salad", icondata::LuSalad),
    project_icon_option!("sandwich", "Sandwich", icondata::LuSandwich),
    project_icon_option!("satellite", "Satellite", icondata::LuSatellite),
    project_icon_option!(
        "satellite-dish",
        "Satellite Dish",
        icondata::LuSatelliteDish
    ),
    project_icon_option!("saudi-riyal", "Saudi Riyal", icondata::LuSaudiRiyal),
    project_icon_option!("save", "Save", icondata::LuSave),
    project_icon_option!("save-all", "Save All", icondata::LuSaveAll),
    project_icon_option!("save-off", "Save Off", icondata::LuSaveOff),
    project_icon_option!("scale", "Scale", icondata::LuScale),
    project_icon_option!("scale-3-d", "Scale 3 D", icondata::LuScale3d),
    project_icon_option!("scaling", "Scaling", icondata::LuScaling),
    project_icon_option!("scan", "Scan", icondata::LuScan),
    project_icon_option!("scan-barcode", "Scan Barcode", icondata::LuScanBarcode),
    project_icon_option!("scan-eye", "Scan Eye", icondata::LuScanEye),
    project_icon_option!("scan-face", "Scan Face", icondata::LuScanFace),
    project_icon_option!("scan-heart", "Scan Heart", icondata::LuScanHeart),
    project_icon_option!("scan-line", "Scan Line", icondata::LuScanLine),
    project_icon_option!("scan-qr-code", "Scan Qr Code", icondata::LuScanQrCode),
    project_icon_option!("scan-search", "Scan Search", icondata::LuScanSearch),
    project_icon_option!("scan-text", "Scan Text", icondata::LuScanText),
    project_icon_option!("school", "School", icondata::LuSchool),
    project_icon_option!("scissors", "Scissors", icondata::LuScissors),
    project_icon_option!(
        "scissors-line-dashed",
        "Scissors Line Dashed",
        icondata::LuScissorsLineDashed
    ),
    project_icon_option!("screen-share", "Screen Share", icondata::LuScreenShare),
    project_icon_option!(
        "screen-share-off",
        "Screen Share Off",
        icondata::LuScreenShareOff
    ),
    project_icon_option!("scroll", "Scroll", icondata::LuScroll),
    project_icon_option!("scroll-text", "Scroll Text", icondata::LuScrollText),
    project_icon_option!("search", "Search", icondata::LuSearch),
    project_icon_option!("search-check", "Search Check", icondata::LuSearchCheck),
    project_icon_option!("search-code", "Search Code", icondata::LuSearchCode),
    project_icon_option!("search-slash", "Search Slash", icondata::LuSearchSlash),
    project_icon_option!("search-x", "Search X", icondata::LuSearchX),
    project_icon_option!("section", "Section", icondata::LuSection),
    project_icon_option!("send", "Send", icondata::LuSend),
    project_icon_option!(
        "send-horizontal",
        "Send Horizontal",
        icondata::LuSendHorizontal
    ),
    project_icon_option!("send-to-back", "Send To Back", icondata::LuSendToBack),
    project_icon_option!(
        "separator-horizontal",
        "Separator Horizontal",
        icondata::LuSeparatorHorizontal
    ),
    project_icon_option!(
        "separator-vertical",
        "Separator Vertical",
        icondata::LuSeparatorVertical
    ),
    project_icon_option!("server-cog", "Server Cog", icondata::LuServerCog),
    project_icon_option!("server-crash", "Server Crash", icondata::LuServerCrash),
    project_icon_option!("server-off", "Server Off", icondata::LuServerOff),
    project_icon_option!("settings", "Settings", icondata::LuSettings),
    project_icon_option!("shapes", "Shapes", icondata::LuShapes),
    project_icon_option!("share", "Share", icondata::LuShare),
    project_icon_option!("share-2", "Share 2", icondata::LuShare2),
    project_icon_option!("sheet", "Sheet", icondata::LuSheet),
    project_icon_option!("shell", "Shell", icondata::LuShell),
    project_icon_option!("shield", "Shield", icondata::LuShield),
    project_icon_option!("shield-alert", "Shield Alert", icondata::LuShieldAlert),
    project_icon_option!("shield-ban", "Shield Ban", icondata::LuShieldBan),
    project_icon_option!("shield-check", "Shield Check", icondata::LuShieldCheck),
    project_icon_option!(
        "shield-ellipsis",
        "Shield Ellipsis",
        icondata::LuShieldEllipsis
    ),
    project_icon_option!("shield-half", "Shield Half", icondata::LuShieldHalf),
    project_icon_option!("shield-minus", "Shield Minus", icondata::LuShieldMinus),
    project_icon_option!("shield-off", "Shield Off", icondata::LuShieldOff),
    project_icon_option!("shield-plus", "Shield Plus", icondata::LuShieldPlus),
    project_icon_option!(
        "shield-question",
        "Shield Question",
        icondata::LuShieldQuestion
    ),
    project_icon_option!("shield-user", "Shield User", icondata::LuShieldUser),
    project_icon_option!("shield-x", "Shield X", icondata::LuShieldX),
    project_icon_option!("ship", "Ship", icondata::LuShip),
    project_icon_option!("ship-wheel", "Ship Wheel", icondata::LuShipWheel),
    project_icon_option!("shirt", "Shirt", icondata::LuShirt),
    project_icon_option!("shopping-bag", "Shopping Bag", icondata::LuShoppingBag),
    project_icon_option!(
        "shopping-basket",
        "Shopping Basket",
        icondata::LuShoppingBasket
    ),
    project_icon_option!("shopping-cart", "Shopping Cart", icondata::LuShoppingCart),
    project_icon_option!("shovel", "Shovel", icondata::LuShovel),
    project_icon_option!("shower-head", "Shower Head", icondata::LuShowerHead),
    project_icon_option!("shredder", "Shredder", icondata::LuShredder),
    project_icon_option!("shrimp", "Shrimp", icondata::LuShrimp),
    project_icon_option!("shrink", "Shrink", icondata::LuShrink),
    project_icon_option!("shrub", "Shrub", icondata::LuShrub),
    project_icon_option!("shuffle", "Shuffle", icondata::LuShuffle),
    project_icon_option!("sigma", "Sigma", icondata::LuSigma),
    project_icon_option!("signal", "Signal", icondata::LuSignal),
    project_icon_option!("signal-high", "Signal High", icondata::LuSignalHigh),
    project_icon_option!("signal-low", "Signal Low", icondata::LuSignalLow),
    project_icon_option!("signal-medium", "Signal Medium", icondata::LuSignalMedium),
    project_icon_option!("signal-zero", "Signal Zero", icondata::LuSignalZero),
    project_icon_option!("signature", "Signature", icondata::LuSignature),
    project_icon_option!("signpost", "Signpost", icondata::LuSignpost),
    project_icon_option!("signpost-big", "Signpost Big", icondata::LuSignpostBig),
    project_icon_option!("siren", "Siren", icondata::LuSiren),
    project_icon_option!("skip-back", "Skip Back", icondata::LuSkipBack),
    project_icon_option!("skip-forward", "Skip Forward", icondata::LuSkipForward),
    project_icon_option!("skull", "Skull", icondata::LuSkull),
    project_icon_option!("slack", "Slack", icondata::LuSlack),
    project_icon_option!("slash", "Slash", icondata::LuSlash),
    project_icon_option!("slice", "Slice", icondata::LuSlice),
    project_icon_option!(
        "sliders-horizontal",
        "Sliders Horizontal",
        icondata::LuSlidersHorizontal
    ),
    project_icon_option!(
        "sliders-vertical",
        "Sliders Vertical",
        icondata::LuSlidersVertical
    ),
    project_icon_option!("smartphone", "Smartphone", icondata::LuSmartphone),
    project_icon_option!(
        "smartphone-charging",
        "Smartphone Charging",
        icondata::LuSmartphoneCharging
    ),
    project_icon_option!(
        "smartphone-nfc",
        "Smartphone Nfc",
        icondata::LuSmartphoneNfc
    ),
    project_icon_option!("smile", "Smile", icondata::LuSmile),
    project_icon_option!("smile-plus", "Smile Plus", icondata::LuSmilePlus),
    project_icon_option!("snail", "Snail", icondata::LuSnail),
    project_icon_option!("snowflake", "Snowflake", icondata::LuSnowflake),
    project_icon_option!(
        "soap-dispenser-droplet",
        "Soap Dispenser Droplet",
        icondata::LuSoapDispenserDroplet
    ),
    project_icon_option!("sofa", "Sofa", icondata::LuSofa),
    project_icon_option!("soup", "Soup", icondata::LuSoup),
    project_icon_option!("space", "Space", icondata::LuSpace),
    project_icon_option!("spade", "Spade", icondata::LuSpade),
    project_icon_option!("sparkle", "Sparkle", icondata::LuSparkle),
    project_icon_option!("sparkles", "Sparkles", icondata::LuSparkles),
    project_icon_option!("speaker", "Speaker", icondata::LuSpeaker),
    project_icon_option!("speech", "Speech", icondata::LuSpeech),
    project_icon_option!("spell-check", "Spell Check", icondata::LuSpellCheck),
    project_icon_option!("spell-check-2", "Spell Check 2", icondata::LuSpellCheck2),
    project_icon_option!("spline", "Spline", icondata::LuSpline),
    project_icon_option!(
        "spline-pointer",
        "Spline Pointer",
        icondata::LuSplinePointer
    ),
    project_icon_option!("split", "Split", icondata::LuSplit),
    project_icon_option!("spray-can", "Spray Can", icondata::LuSprayCan),
    project_icon_option!("sprout", "Sprout", icondata::LuSprout),
    project_icon_option!("square", "Square", icondata::LuSquare),
    project_icon_option!(
        "square-activity",
        "Square Activity",
        icondata::LuSquareActivity
    ),
    project_icon_option!(
        "square-arrow-down",
        "Square Arrow Down",
        icondata::LuSquareArrowDown
    ),
    project_icon_option!(
        "square-arrow-down-left",
        "Square Arrow Down Left",
        icondata::LuSquareArrowDownLeft
    ),
    project_icon_option!(
        "square-arrow-down-right",
        "Square Arrow Down Right",
        icondata::LuSquareArrowDownRight
    ),
    project_icon_option!(
        "square-arrow-left",
        "Square Arrow Left",
        icondata::LuSquareArrowLeft
    ),
    project_icon_option!(
        "square-arrow-out-down-left",
        "Square Arrow Out Down Left",
        icondata::LuSquareArrowOutDownLeft
    ),
    project_icon_option!(
        "square-arrow-out-down-right",
        "Square Arrow Out Down Right",
        icondata::LuSquareArrowOutDownRight
    ),
    project_icon_option!(
        "square-arrow-out-up-left",
        "Square Arrow Out Up Left",
        icondata::LuSquareArrowOutUpLeft
    ),
    project_icon_option!(
        "square-arrow-out-up-right",
        "Square Arrow Out Up Right",
        icondata::LuSquareArrowOutUpRight
    ),
    project_icon_option!(
        "square-arrow-right",
        "Square Arrow Right",
        icondata::LuSquareArrowRight
    ),
    project_icon_option!(
        "square-arrow-up",
        "Square Arrow Up",
        icondata::LuSquareArrowUp
    ),
    project_icon_option!(
        "square-arrow-up-left",
        "Square Arrow Up Left",
        icondata::LuSquareArrowUpLeft
    ),
    project_icon_option!(
        "square-arrow-up-right",
        "Square Arrow Up Right",
        icondata::LuSquareArrowUpRight
    ),
    project_icon_option!(
        "square-asterisk",
        "Square Asterisk",
        icondata::LuSquareAsterisk
    ),
    project_icon_option!(
        "square-bottom-dashed-scissors",
        "Square Bottom Dashed Scissors",
        icondata::LuSquareBottomDashedScissors
    ),
    project_icon_option!(
        "square-chart-gantt",
        "Square Chart Gantt",
        icondata::LuSquareChartGantt
    ),
    project_icon_option!("square-check", "Square Check", icondata::LuSquareCheck),
    project_icon_option!(
        "square-check-big",
        "Square Check Big",
        icondata::LuSquareCheckBig
    ),
    project_icon_option!(
        "square-chevron-down",
        "Square Chevron Down",
        icondata::LuSquareChevronDown
    ),
    project_icon_option!(
        "square-chevron-left",
        "Square Chevron Left",
        icondata::LuSquareChevronLeft
    ),
    project_icon_option!(
        "square-chevron-right",
        "Square Chevron Right",
        icondata::LuSquareChevronRight
    ),
    project_icon_option!(
        "square-chevron-up",
        "Square Chevron Up",
        icondata::LuSquareChevronUp
    ),
    project_icon_option!("square-code", "Square Code", icondata::LuSquareCode),
    project_icon_option!("square-dashed", "Square Dashed", icondata::LuSquareDashed),
    project_icon_option!(
        "square-dashed-bottom",
        "Square Dashed Bottom",
        icondata::LuSquareDashedBottom
    ),
    project_icon_option!(
        "square-dashed-bottom-code",
        "Square Dashed Bottom Code",
        icondata::LuSquareDashedBottomCode
    ),
    project_icon_option!(
        "square-dashed-kanban",
        "Square Dashed Kanban",
        icondata::LuSquareDashedKanban
    ),
    project_icon_option!(
        "square-dashed-mouse-pointer",
        "Square Dashed Mouse Pointer",
        icondata::LuSquareDashedMousePointer
    ),
    project_icon_option!(
        "square-dashed-top-solid",
        "Square Dashed Top Solid",
        icondata::LuSquareDashedTopSolid
    ),
    project_icon_option!("square-divide", "Square Divide", icondata::LuSquareDivide),
    project_icon_option!("square-dot", "Square Dot", icondata::LuSquareDot),
    project_icon_option!("square-equal", "Square Equal", icondata::LuSquareEqual),
    project_icon_option!(
        "square-function",
        "Square Function",
        icondata::LuSquareFunction
    ),
    project_icon_option!("square-kanban", "Square Kanban", icondata::LuSquareKanban),
    project_icon_option!(
        "square-library",
        "Square Library",
        icondata::LuSquareLibrary
    ),
    project_icon_option!("square-m", "Square M", icondata::LuSquareM),
    project_icon_option!("square-menu", "Square Menu", icondata::LuSquareMenu),
    project_icon_option!("square-minus", "Square Minus", icondata::LuSquareMinus),
    project_icon_option!(
        "square-mouse-pointer",
        "Square Mouse Pointer",
        icondata::LuSquareMousePointer
    ),
    project_icon_option!(
        "square-parking",
        "Square Parking",
        icondata::LuSquareParking
    ),
    project_icon_option!(
        "square-parking-off",
        "Square Parking Off",
        icondata::LuSquareParkingOff
    ),
    project_icon_option!("square-pen", "Square Pen", icondata::LuSquarePen),
    project_icon_option!(
        "square-percent",
        "Square Percent",
        icondata::LuSquarePercent
    ),
    project_icon_option!("square-pi", "Square Pi", icondata::LuSquarePi),
    project_icon_option!(
        "square-pilcrow",
        "Square Pilcrow",
        icondata::LuSquarePilcrow
    ),
    project_icon_option!("square-play", "Square Play", icondata::LuSquarePlay),
    project_icon_option!("square-plus", "Square Plus", icondata::LuSquarePlus),
    project_icon_option!("square-power", "Square Power", icondata::LuSquarePower),
    project_icon_option!(
        "square-radical",
        "Square Radical",
        icondata::LuSquareRadical
    ),
    project_icon_option!(
        "square-round-corner",
        "Square Round Corner",
        icondata::LuSquareRoundCorner
    ),
    project_icon_option!(
        "square-scissors",
        "Square Scissors",
        icondata::LuSquareScissors
    ),
    project_icon_option!("square-sigma", "Square Sigma", icondata::LuSquareSigma),
    project_icon_option!("square-slash", "Square Slash", icondata::LuSquareSlash),
    project_icon_option!(
        "square-split-horizontal",
        "Square Split Horizontal",
        icondata::LuSquareSplitHorizontal
    ),
    project_icon_option!(
        "square-split-vertical",
        "Square Split Vertical",
        icondata::LuSquareSplitVertical
    ),
    project_icon_option!("square-square", "Square Square", icondata::LuSquareSquare),
    project_icon_option!("square-stack", "Square Stack", icondata::LuSquareStack),
    project_icon_option!(
        "square-terminal",
        "Square Terminal",
        icondata::LuSquareTerminal
    ),
    project_icon_option!("square-user", "Square User", icondata::LuSquareUser),
    project_icon_option!(
        "square-user-round",
        "Square User Round",
        icondata::LuSquareUserRound
    ),
    project_icon_option!("square-x", "Square X", icondata::LuSquareX),
    project_icon_option!(
        "squares-exclude",
        "Squares Exclude",
        icondata::LuSquaresExclude
    ),
    project_icon_option!(
        "squares-intersect",
        "Squares Intersect",
        icondata::LuSquaresIntersect
    ),
    project_icon_option!(
        "squares-subtract",
        "Squares Subtract",
        icondata::LuSquaresSubtract
    ),
    project_icon_option!("squares-unite", "Squares Unite", icondata::LuSquaresUnite),
    project_icon_option!("squircle", "Squircle", icondata::LuSquircle),
    project_icon_option!("squirrel", "Squirrel", icondata::LuSquirrel),
    project_icon_option!("stamp", "Stamp", icondata::LuStamp),
    project_icon_option!("star", "Star", icondata::LuStar),
    project_icon_option!("star-half", "Star Half", icondata::LuStarHalf),
    project_icon_option!("star-off", "Star Off", icondata::LuStarOff),
    project_icon_option!("step-back", "Step Back", icondata::LuStepBack),
    project_icon_option!("step-forward", "Step Forward", icondata::LuStepForward),
    project_icon_option!("stethoscope", "Stethoscope", icondata::LuStethoscope),
    project_icon_option!("sticker", "Sticker", icondata::LuSticker),
    project_icon_option!("sticky-note", "Sticky Note", icondata::LuStickyNote),
    project_icon_option!("store", "Store", icondata::LuStore),
    project_icon_option!(
        "stretch-horizontal",
        "Stretch Horizontal",
        icondata::LuStretchHorizontal
    ),
    project_icon_option!(
        "stretch-vertical",
        "Stretch Vertical",
        icondata::LuStretchVertical
    ),
    project_icon_option!("strikethrough", "Strikethrough", icondata::LuStrikethrough),
    project_icon_option!("subscript", "Subscript", icondata::LuSubscript),
    project_icon_option!("sun", "Sun", icondata::LuSun),
    project_icon_option!("sun-dim", "Sun Dim", icondata::LuSunDim),
    project_icon_option!("sun-medium", "Sun Medium", icondata::LuSunMedium),
    project_icon_option!("sun-moon", "Sun Moon", icondata::LuSunMoon),
    project_icon_option!("sun-snow", "Sun Snow", icondata::LuSunSnow),
    project_icon_option!("sunrise", "Sunrise", icondata::LuSunrise),
    project_icon_option!("sunset", "Sunset", icondata::LuSunset),
    project_icon_option!("superscript", "Superscript", icondata::LuSuperscript),
    project_icon_option!("swatch-book", "Swatch Book", icondata::LuSwatchBook),
    project_icon_option!("swiss-franc", "Swiss Franc", icondata::LuSwissFranc),
    project_icon_option!("switch-camera", "Switch Camera", icondata::LuSwitchCamera),
    project_icon_option!("sword", "Sword", icondata::LuSword),
    project_icon_option!("swords", "Swords", icondata::LuSwords),
    project_icon_option!("syringe", "Syringe", icondata::LuSyringe),
    project_icon_option!("table", "Table", icondata::LuTable),
    project_icon_option!("table-2", "Table 2", icondata::LuTable2),
    project_icon_option!(
        "table-cells-merge",
        "Table Cells Merge",
        icondata::LuTableCellsMerge
    ),
    project_icon_option!(
        "table-cells-split",
        "Table Cells Split",
        icondata::LuTableCellsSplit
    ),
    project_icon_option!(
        "table-columns-split",
        "Table Columns Split",
        icondata::LuTableColumnsSplit
    ),
    project_icon_option!(
        "table-of-contents",
        "Table Of Contents",
        icondata::LuTableOfContents
    ),
    project_icon_option!(
        "table-properties",
        "Table Properties",
        icondata::LuTableProperties
    ),
    project_icon_option!(
        "table-rows-split",
        "Table Rows Split",
        icondata::LuTableRowsSplit
    ),
    project_icon_option!("tablet", "Tablet", icondata::LuTablet),
    project_icon_option!(
        "tablet-smartphone",
        "Tablet Smartphone",
        icondata::LuTabletSmartphone
    ),
    project_icon_option!("tablets", "Tablets", icondata::LuTablets),
    project_icon_option!("tag", "Tag", icondata::LuTag),
    project_icon_option!("tags", "Tags", icondata::LuTags),
    project_icon_option!("tally-1", "Tally 1", icondata::LuTally1),
    project_icon_option!("tally-2", "Tally 2", icondata::LuTally2),
    project_icon_option!("tally-3", "Tally 3", icondata::LuTally3),
    project_icon_option!("tally-4", "Tally 4", icondata::LuTally4),
    project_icon_option!("tally-5", "Tally 5", icondata::LuTally5),
    project_icon_option!("tangent", "Tangent", icondata::LuTangent),
    project_icon_option!("target", "Target", icondata::LuTarget),
    project_icon_option!("telescope", "Telescope", icondata::LuTelescope),
    project_icon_option!("tent", "Tent", icondata::LuTent),
    project_icon_option!("tent-tree", "Tent Tree", icondata::LuTentTree),
    project_icon_option!("test-tube", "Test Tube", icondata::LuTestTube),
    project_icon_option!(
        "test-tube-diagonal",
        "Test Tube Diagonal",
        icondata::LuTestTubeDiagonal
    ),
    project_icon_option!("test-tubes", "Test Tubes", icondata::LuTestTubes),
    project_icon_option!("text", "Text", icondata::LuText),
    project_icon_option!("text-cursor", "Text Cursor", icondata::LuTextCursor),
    project_icon_option!(
        "text-cursor-input",
        "Text Cursor Input",
        icondata::LuTextCursorInput
    ),
    project_icon_option!("text-quote", "Text Quote", icondata::LuTextQuote),
    project_icon_option!("text-search", "Text Search", icondata::LuTextSearch),
    project_icon_option!("text-select", "Text Select", icondata::LuTextSelect),
    project_icon_option!("theater", "Theater", icondata::LuTheater),
    project_icon_option!("thermometer", "Thermometer", icondata::LuThermometer),
    project_icon_option!(
        "thermometer-snowflake",
        "Thermometer Snowflake",
        icondata::LuThermometerSnowflake
    ),
    project_icon_option!(
        "thermometer-sun",
        "Thermometer Sun",
        icondata::LuThermometerSun
    ),
    project_icon_option!("thumbs-down", "Thumbs Down", icondata::LuThumbsDown),
    project_icon_option!("thumbs-up", "Thumbs Up", icondata::LuThumbsUp),
    project_icon_option!("ticket", "Ticket", icondata::LuTicket),
    project_icon_option!("ticket-check", "Ticket Check", icondata::LuTicketCheck),
    project_icon_option!("ticket-minus", "Ticket Minus", icondata::LuTicketMinus),
    project_icon_option!(
        "ticket-percent",
        "Ticket Percent",
        icondata::LuTicketPercent
    ),
    project_icon_option!("ticket-plus", "Ticket Plus", icondata::LuTicketPlus),
    project_icon_option!("ticket-slash", "Ticket Slash", icondata::LuTicketSlash),
    project_icon_option!("ticket-x", "Ticket X", icondata::LuTicketX),
    project_icon_option!("tickets", "Tickets", icondata::LuTickets),
    project_icon_option!("tickets-plane", "Tickets Plane", icondata::LuTicketsPlane),
    project_icon_option!("timer", "Timer", icondata::LuTimer),
    project_icon_option!("timer-off", "Timer Off", icondata::LuTimerOff),
    project_icon_option!("timer-reset", "Timer Reset", icondata::LuTimerReset),
    project_icon_option!("toggle-left", "Toggle Left", icondata::LuToggleLeft),
    project_icon_option!("toggle-right", "Toggle Right", icondata::LuToggleRight),
    project_icon_option!("toilet", "Toilet", icondata::LuToilet),
    project_icon_option!("tornado", "Tornado", icondata::LuTornado),
    project_icon_option!("torus", "Torus", icondata::LuTorus),
    project_icon_option!("touchpad", "Touchpad", icondata::LuTouchpad),
    project_icon_option!("touchpad-off", "Touchpad Off", icondata::LuTouchpadOff),
    project_icon_option!("tower-control", "Tower Control", icondata::LuTowerControl),
    project_icon_option!("toy-brick", "Toy Brick", icondata::LuToyBrick),
    project_icon_option!("tractor", "Tractor", icondata::LuTractor),
    project_icon_option!("traffic-cone", "Traffic Cone", icondata::LuTrafficCone),
    project_icon_option!("train-front", "Train Front", icondata::LuTrainFront),
    project_icon_option!(
        "train-front-tunnel",
        "Train Front Tunnel",
        icondata::LuTrainFrontTunnel
    ),
    project_icon_option!("train-track", "Train Track", icondata::LuTrainTrack),
    project_icon_option!("tram-front", "Tram Front", icondata::LuTramFront),
    project_icon_option!("transgender", "Transgender", icondata::LuTransgender),
    project_icon_option!("trash", "Trash", icondata::LuTrash),
    project_icon_option!("trash-2", "Trash 2", icondata::LuTrash2),
    project_icon_option!(
        "tree-deciduous",
        "Tree Deciduous",
        icondata::LuTreeDeciduous
    ),
    project_icon_option!("tree-palm", "Tree Palm", icondata::LuTreePalm),
    project_icon_option!("tree-pine", "Tree Pine", icondata::LuTreePine),
    project_icon_option!("trees", "Trees", icondata::LuTrees),
    project_icon_option!("trello", "Trello", icondata::LuTrello),
    project_icon_option!("trending-down", "Trending Down", icondata::LuTrendingDown),
    project_icon_option!("trending-up", "Trending Up", icondata::LuTrendingUp),
    project_icon_option!(
        "trending-up-down",
        "Trending Up Down",
        icondata::LuTrendingUpDown
    ),
    project_icon_option!("triangle", "Triangle", icondata::LuTriangle),
    project_icon_option!(
        "triangle-alert",
        "Triangle Alert",
        icondata::LuTriangleAlert
    ),
    project_icon_option!(
        "triangle-dashed",
        "Triangle Dashed",
        icondata::LuTriangleDashed
    ),
    project_icon_option!(
        "triangle-right",
        "Triangle Right",
        icondata::LuTriangleRight
    ),
    project_icon_option!("trophy", "Trophy", icondata::LuTrophy),
    project_icon_option!("truck", "Truck", icondata::LuTruck),
    project_icon_option!(
        "truck-electric",
        "Truck Electric",
        icondata::LuTruckElectric
    ),
    project_icon_option!("turtle", "Turtle", icondata::LuTurtle),
    project_icon_option!("tv", "Tv", icondata::LuTv),
    project_icon_option!("tv-minimal", "Tv Minimal", icondata::LuTvMinimal),
    project_icon_option!(
        "tv-minimal-play",
        "Tv Minimal Play",
        icondata::LuTvMinimalPlay
    ),
    project_icon_option!("twitch", "Twitch", icondata::LuTwitch),
    project_icon_option!("twitter", "Twitter", icondata::LuTwitter),
    project_icon_option!("type", "Type", icondata::LuType),
    project_icon_option!("type-outline", "Type Outline", icondata::LuTypeOutline),
    project_icon_option!("umbrella", "Umbrella", icondata::LuUmbrella),
    project_icon_option!("umbrella-off", "Umbrella Off", icondata::LuUmbrellaOff),
    project_icon_option!("underline", "Underline", icondata::LuUnderline),
    project_icon_option!("undo", "Undo", icondata::LuUndo),
    project_icon_option!("undo-2", "Undo 2", icondata::LuUndo2),
    project_icon_option!("undo-dot", "Undo Dot", icondata::LuUndoDot),
    project_icon_option!(
        "unfold-horizontal",
        "Unfold Horizontal",
        icondata::LuUnfoldHorizontal
    ),
    project_icon_option!(
        "unfold-vertical",
        "Unfold Vertical",
        icondata::LuUnfoldVertical
    ),
    project_icon_option!("ungroup", "Ungroup", icondata::LuUngroup),
    project_icon_option!("university", "University", icondata::LuUniversity),
    project_icon_option!("unlink", "Unlink", icondata::LuUnlink),
    project_icon_option!("unlink-2", "Unlink 2", icondata::LuUnlink2),
    project_icon_option!("unplug", "Unplug", icondata::LuUnplug),
    project_icon_option!("upload", "Upload", icondata::LuUpload),
    project_icon_option!("usb", "Usb", icondata::LuUsb),
    project_icon_option!("user", "User", icondata::LuUser),
    project_icon_option!("user-check", "User Check", icondata::LuUserCheck),
    project_icon_option!("user-cog", "User Cog", icondata::LuUserCog),
    project_icon_option!("user-lock", "User Lock", icondata::LuUserLock),
    project_icon_option!("user-minus", "User Minus", icondata::LuUserMinus),
    project_icon_option!("user-pen", "User Pen", icondata::LuUserPen),
    project_icon_option!("user-plus", "User Plus", icondata::LuUserPlus),
    project_icon_option!("user-round", "User Round", icondata::LuUserRound),
    project_icon_option!(
        "user-round-check",
        "User Round Check",
        icondata::LuUserRoundCheck
    ),
    project_icon_option!("user-round-cog", "User Round Cog", icondata::LuUserRoundCog),
    project_icon_option!(
        "user-round-minus",
        "User Round Minus",
        icondata::LuUserRoundMinus
    ),
    project_icon_option!("user-round-pen", "User Round Pen", icondata::LuUserRoundPen),
    project_icon_option!(
        "user-round-plus",
        "User Round Plus",
        icondata::LuUserRoundPlus
    ),
    project_icon_option!(
        "user-round-search",
        "User Round Search",
        icondata::LuUserRoundSearch
    ),
    project_icon_option!("user-round-x", "User Round X", icondata::LuUserRoundX),
    project_icon_option!("user-search", "User Search", icondata::LuUserSearch),
    project_icon_option!("user-x", "User X", icondata::LuUserX),
    project_icon_option!("users", "Users", icondata::LuUsers),
    project_icon_option!("users-round", "Users Round", icondata::LuUsersRound),
    project_icon_option!("utensils", "Utensils", icondata::LuUtensils),
    project_icon_option!(
        "utensils-crossed",
        "Utensils Crossed",
        icondata::LuUtensilsCrossed
    ),
    project_icon_option!("utility-pole", "Utility Pole", icondata::LuUtilityPole),
    project_icon_option!("variable", "Variable", icondata::LuVariable),
    project_icon_option!("vault", "Vault", icondata::LuVault),
    project_icon_option!("vegan", "Vegan", icondata::LuVegan),
    project_icon_option!("venetian-mask", "Venetian Mask", icondata::LuVenetianMask),
    project_icon_option!("venus", "Venus", icondata::LuVenus),
    project_icon_option!("venus-and-mars", "Venus And Mars", icondata::LuVenusAndMars),
    project_icon_option!("vibrate", "Vibrate", icondata::LuVibrate),
    project_icon_option!("vibrate-off", "Vibrate Off", icondata::LuVibrateOff),
    project_icon_option!("video", "Video", icondata::LuVideo),
    project_icon_option!("video-off", "Video Off", icondata::LuVideoOff),
    project_icon_option!("videotape", "Videotape", icondata::LuVideotape),
    project_icon_option!("view", "View", icondata::LuView),
    project_icon_option!("voicemail", "Voicemail", icondata::LuVoicemail),
    project_icon_option!("volleyball", "Volleyball", icondata::LuVolleyball),
    project_icon_option!("volume", "Volume", icondata::LuVolume),
    project_icon_option!("volume-1", "Volume 1", icondata::LuVolume1),
    project_icon_option!("volume-2", "Volume 2", icondata::LuVolume2),
    project_icon_option!("volume-off", "Volume Off", icondata::LuVolumeOff),
    project_icon_option!("volume-x", "Volume X", icondata::LuVolumeX),
    project_icon_option!("vote", "Vote", icondata::LuVote),
    project_icon_option!("wallet", "Wallet", icondata::LuWallet),
    project_icon_option!("wallet-cards", "Wallet Cards", icondata::LuWalletCards),
    project_icon_option!(
        "wallet-minimal",
        "Wallet Minimal",
        icondata::LuWalletMinimal
    ),
    project_icon_option!("wallpaper", "Wallpaper", icondata::LuWallpaper),
    project_icon_option!("wand", "Wand", icondata::LuWand),
    project_icon_option!("wand-sparkles", "Wand Sparkles", icondata::LuWandSparkles),
    project_icon_option!("warehouse", "Warehouse", icondata::LuWarehouse),
    project_icon_option!(
        "washing-machine",
        "Washing Machine",
        icondata::LuWashingMachine
    ),
    project_icon_option!("watch", "Watch", icondata::LuWatch),
    project_icon_option!("waves", "Waves", icondata::LuWaves),
    project_icon_option!("waves-ladder", "Waves Ladder", icondata::LuWavesLadder),
    project_icon_option!("waypoints", "Waypoints", icondata::LuWaypoints),
    project_icon_option!("webcam", "Webcam", icondata::LuWebcam),
    project_icon_option!("webhook", "Webhook", icondata::LuWebhook),
    project_icon_option!("webhook-off", "Webhook Off", icondata::LuWebhookOff),
    project_icon_option!("weight", "Weight", icondata::LuWeight),
    project_icon_option!("wheat", "Wheat", icondata::LuWheat),
    project_icon_option!("wheat-off", "Wheat Off", icondata::LuWheatOff),
    project_icon_option!("whole-word", "Whole Word", icondata::LuWholeWord),
    project_icon_option!("wifi", "Wifi", icondata::LuWifi),
    project_icon_option!("wifi-high", "Wifi High", icondata::LuWifiHigh),
    project_icon_option!("wifi-low", "Wifi Low", icondata::LuWifiLow),
    project_icon_option!("wifi-off", "Wifi Off", icondata::LuWifiOff),
    project_icon_option!("wifi-pen", "Wifi Pen", icondata::LuWifiPen),
    project_icon_option!("wifi-zero", "Wifi Zero", icondata::LuWifiZero),
    project_icon_option!("wind", "Wind", icondata::LuWind),
    project_icon_option!(
        "wind-arrow-down",
        "Wind Arrow Down",
        icondata::LuWindArrowDown
    ),
    project_icon_option!("wine", "Wine", icondata::LuWine),
    project_icon_option!("wine-off", "Wine Off", icondata::LuWineOff),
    project_icon_option!("worm", "Worm", icondata::LuWorm),
    project_icon_option!("wrap-text", "Wrap Text", icondata::LuWrapText),
    project_icon_option!("x", "X", icondata::LuX),
    project_icon_option!("youtube", "Youtube", icondata::LuYoutube),
    project_icon_option!("zap", "Zap", icondata::LuZap),
    project_icon_option!("zap-off", "Zap Off", icondata::LuZapOff),
    project_icon_option!("zoom-in", "Zoom In", icondata::LuZoomIn),
    project_icon_option!("zoom-out", "Zoom Out", icondata::LuZoomOut),
];
