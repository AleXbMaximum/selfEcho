import SelfEchoCore
import Synchronization

/// An event and its place in the order the core sent it.
public struct NumberedEvent: Sendable {
    public let number: UInt64
    public let event: Event
}

/// Receives the core's events on its thread and hands them, in order, to one consumer.
///
/// Every event is numbered. A read taken after `lastNumber` was `n` already reflects every event
/// numbered up to `n`, which is how `Timeline` tells a stale event from a fresh one.
public final class EventRelay: Listener, Sendable {
    public let events: AsyncStream<NumberedEvent>
    private let continuation: AsyncStream<NumberedEvent>.Continuation
    private let counter = Mutex<UInt64>(0)

    public init() {
        (events, continuation) = AsyncStream.makeStream(bufferingPolicy: .unbounded)
    }

    public var lastNumber: UInt64 {
        counter.withLock { $0 }
    }

    public func onEvent(event: Event) {
        // Numbering and yielding under one lock keeps the stream in number order.
        counter.withLock { last in
            last += 1
            continuation.yield(NumberedEvent(number: last, event: event))
        }
    }

    public func finish() {
        continuation.finish()
    }
}
