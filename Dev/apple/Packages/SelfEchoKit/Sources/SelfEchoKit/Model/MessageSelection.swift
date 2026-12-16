/// The messages chosen together in a timeline, to drag or send at once.
public struct MessageSelection: Equatable, Sendable {
    public enum Click: Sendable {
        /// A click without a modifier, which lets go of the selection.
        case plain
        /// Command-click: adds the message, or takes it out again.
        case toggle
        /// Shift-click: everything from the last message toggled to this one.
        case extend

        /// Shift wins over Command, as in Finder's lists.
        public init(command: Bool, shift: Bool) {
            self = shift ? .extend : command ? .toggle : .plain
        }
    }

    public private(set) var ids: Set<String> = []
    /// Where an extended range starts.
    public private(set) var anchor: String?

    public init() {}

    public var isEmpty: Bool {
        ids.isEmpty
    }

    public func contains(_ id: String) -> Bool {
        ids.contains(id)
    }

    /// `shown` is the timeline's messages, oldest first. Returns whether the click chose or let go
    /// of messages; only a plain click with nothing chosen is left to the message itself.
    @discardableResult
    public mutating func click(_ id: String, _ click: Click, shown: [String]) -> Bool {
        switch click {
        case .plain:
            let hadChoice = !ids.isEmpty
            clear()
            return hadChoice
        case .toggle:
            if ids.remove(id) == nil { ids.insert(id) }
            anchor = id
        case .extend:
            guard let anchor, let from = shown.firstIndex(of: anchor), let to = shown.firstIndex(of: id) else {
                ids.insert(id)
                anchor = id
                return true
            }
            ids.formUnion(shown[min(from, to)...max(from, to)])
        }
        return true
    }

    public mutating func clear() {
        ids.removeAll()
        anchor = nil
    }

    /// What a drag or Send to that starts on `id` takes, oldest first: the whole selection when
    /// `id` is part of it, else that message alone.
    public func carried(from id: String, shown: [String]) -> [String] {
        guard ids.contains(id) else { return [id] }
        return shown.filter(ids.contains)
    }

    /// Lets go of messages the timeline no longer shows.
    public mutating func keep(only shown: [String]) {
        let present = Set(shown)
        ids.formIntersection(present)
        if let anchor, !present.contains(anchor) { self.anchor = nil }
    }
}
