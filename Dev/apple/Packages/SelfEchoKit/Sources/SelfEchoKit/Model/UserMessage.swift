import Foundation
import SelfEchoCore

/// The words to show for an error. The core writes every `SelfEchoError` for the user already.
public func userMessage(for error: any Error) -> String {
    if let error = error as? SelfEchoError {
        switch error {
        case .WrongCode(let message), .NotInviting(let message), .Unreachable(let message),
             .AlreadyInGroup(let message), .NotFound(let message), .Invalid(let message),
             .Failed(let message):
            return message
        }
    }
    return error.localizedDescription
}
