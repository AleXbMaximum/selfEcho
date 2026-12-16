/// The messages chosen together in a timeline, to drag or send at once.
public struct MessageSelection: Equatable, Sendable {
    public enum Click: Sendable {
        /// A click without a modifier, which lets go of the selection.
        case plain
        /// Command-click: adds the message, or takes it out again.
        case toggle
        /// Shift-click: everything from the last message toggled to this one.
        case extend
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

    /// `shown` is the timeline's messages, oldest first.
    public mutating func click(_ id: String, _ click: Click, shown: [String]) {
        switch click {
        case .plain:
            clear()
        case .toggle:
            if ids.remove(id) == nil { ids.insert(id) }
            anchor = id
        case .extend:
            guard let anchor, let from = shown.firstIndex(of: anchor), let to = shown.firstIndex(of: id) else {
                ids.insert(id)
                anchor = id
                return
            }
            ids.formUnion(shown[min(from, to)...max(from, to)])
        }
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
