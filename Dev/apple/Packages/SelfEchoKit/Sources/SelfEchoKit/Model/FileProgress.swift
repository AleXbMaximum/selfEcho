import Foundation

/// How far a file has come, from the core's `Progress` events.
public struct FileProgress: Equatable, Sendable {
    public private(set) var done: UInt64
    public private(set) var size: UInt64
    private var firstDone: UInt64
    private var firstAt: Date
    private var lastAt: Date

    public init(done: UInt64, size: UInt64, at date: Date) {
        self.done = done
        self.size = size
        firstDone = done
        firstAt = date
        lastAt = date
    }

    public mutating func update(done: UInt64, size: UInt64, at date: Date) {
        if done < self.done {
            self = FileProgress(done: done, size: size, at: date)
            return
        }
        self.done = done
        self.size = size
        lastAt = date
    }

    public var fraction: Double {
        size == 0 ? 0 : min(1, Double(done) / Double(size))
    }

    /// The time left at the rate seen so far; `nil` until a second has been measured.
    public var secondsLeft: Double? {
        let elapsed = lastAt.timeIntervalSince(firstAt)
        let moved = done > firstDone ? Double(done - firstDone) : 0
        guard elapsed >= 1, moved > 0 else { return nil }
        return Double(size > done ? size - done : 0) / (moved / elapsed)
    }
}
