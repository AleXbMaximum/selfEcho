/// What Return does in the message field.
public enum ReturnKeyAction: Equatable, Sendable {
    case send
    case newLine
    /// An input method is composing, and Return is its to confirm the text.
    case leaveToInputMethod
}

public enum ComposerKeys {
    public static func returnKey(shift: Bool, option: Bool, composing: Bool) -> ReturnKeyAction {
        if composing { return .leaveToInputMethod }
        if shift || option { return .newLine }
        return .send
    }
}
