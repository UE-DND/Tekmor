import CoreGraphics

/// Evaluates vertical scroll geometry transitions to decide when console auto-follow should pause
/// on manual upward scrolling or resume after returning to the bottom.
public struct ConsoleAutoFollow: Sendable {
  /// A snapshot of vertical scroll viewport geometry in content coordinates.
  public struct Metrics: Equatable, Sendable {
    public let offsetY: CGFloat
    public let visibleHeight: CGFloat
    public let contentHeight: CGFloat

    /// Creates a scroll geometry snapshot.
    public init(offsetY: CGFloat, visibleHeight: CGFloat, contentHeight: CGFloat) {
      self.offsetY = offsetY
      self.visibleHeight = visibleHeight
      self.contentHeight = contentHeight
    }

    /// Distance in points from the bottom of the visible viewport to the bottom of the content.
    public var distanceFromBottom: CGFloat {
      max(0, contentHeight - (offsetY + visibleHeight))
    }

    /// Whether the content exceeds the visible viewport height.
    public var isOverflowing: Bool {
      contentHeight > visibleHeight + 1
    }
  }

  /// Returns an updated follow state when a scroll transition reflects user intent, or `nil` when
  /// the current follow state should remain unchanged.
  public static func nextFollowState(
    from previous: Metrics,
    to current: Metrics,
    isFollowing: Bool,
    hasActiveSearch: Bool
  ) -> Bool? {
    guard current.isOverflowing, current.visibleHeight == previous.visibleHeight else {
      return nil
    }

    if isFollowing {
      let scrolledUp = current.offsetY < previous.offsetY
      let contentDidNotShrink = current.contentHeight >= previous.contentHeight - 1
      let awayFromBottom = current.distanceFromBottom > 24
      if scrolledUp && contentDidNotShrink && awayFromBottom {
        return false
      }
      return nil
    }

    guard !hasActiveSearch else { return nil }
    let scrolledDown = current.offsetY > previous.offsetY
    let reachedBottom = current.distanceFromBottom <= 12
    if scrolledDown && reachedBottom {
      return true
    }
    return nil
  }
}
