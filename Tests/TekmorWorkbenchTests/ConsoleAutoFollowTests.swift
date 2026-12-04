import CoreGraphics
import TekmorWorkbench
import Testing

@Suite("Console auto-follow")
struct ConsoleAutoFollowTests {
  @Test func keepsFollowingDuringStreamingAppendsAndTopEviction() {
    let atBottom = ConsoleAutoFollow.Metrics(offsetY: 600, visibleHeight: 400, contentHeight: 1000)
    let appended = ConsoleAutoFollow.Metrics(offsetY: 600, visibleHeight: 400, contentHeight: 1040)
    let scrolledDown = ConsoleAutoFollow.Metrics(
      offsetY: 640, visibleHeight: 400, contentHeight: 1040)
    let evicted = ConsoleAutoFollow.Metrics(offsetY: 300, visibleHeight: 400, contentHeight: 700)

    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: atBottom, to: appended, isFollowing: true, hasActiveSearch: false) == nil)
    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: appended, to: scrolledDown, isFollowing: true, hasActiveSearch: false) == nil)
    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: scrolledDown, to: evicted, isFollowing: true, hasActiveSearch: false) == nil)
  }

  @Test func pausesFollowWhenUserScrollsUpAwayFromBottom() {
    let atBottom = ConsoleAutoFollow.Metrics(offsetY: 600, visibleHeight: 400, contentHeight: 1000)
    let scrolledUp = ConsoleAutoFollow.Metrics(
      offsetY: 540, visibleHeight: 400, contentHeight: 1020)

    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: atBottom, to: scrolledUp, isFollowing: true, hasActiveSearch: false) == false)
  }

  @Test func doesNotPauseOnWindowResizeAtBottom() {
    let before = ConsoleAutoFollow.Metrics(offsetY: 600, visibleHeight: 400, contentHeight: 1000)
    let tallerWindow = ConsoleAutoFollow.Metrics(
      offsetY: 500, visibleHeight: 500, contentHeight: 1000)

    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: before, to: tallerWindow, isFollowing: true, hasActiveSearch: false) == nil)
    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: tallerWindow, to: before, isFollowing: false, hasActiveSearch: false) == nil)
  }

  @Test func changesFollowStateDuringSlowScrolling() {
    let justInsidePauseThreshold = ConsoleAutoFollow.Metrics(
      offsetY: 576, visibleHeight: 400, contentHeight: 1000)
    let justOutsidePauseThreshold = ConsoleAutoFollow.Metrics(
      offsetY: 575, visibleHeight: 400, contentHeight: 1000)
    let justOutsideResumeThreshold = ConsoleAutoFollow.Metrics(
      offsetY: 587, visibleHeight: 400, contentHeight: 1000)
    let justInsideResumeThreshold = ConsoleAutoFollow.Metrics(
      offsetY: 588, visibleHeight: 400, contentHeight: 1000)

    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: justInsidePauseThreshold, to: justOutsidePauseThreshold,
        isFollowing: true, hasActiveSearch: false) == false)
    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: justOutsideResumeThreshold, to: justInsideResumeThreshold,
        isFollowing: false, hasActiveSearch: false) == true)
  }

  @Test func resumesFollowWhenUserScrollsBackToBottomUnlessSearching() {
    let midList = ConsoleAutoFollow.Metrics(offsetY: 400, visibleHeight: 400, contentHeight: 1000)
    let atBottom = ConsoleAutoFollow.Metrics(offsetY: 595, visibleHeight: 400, contentHeight: 1000)

    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: midList, to: atBottom, isFollowing: false, hasActiveSearch: false) == true)
    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: midList, to: atBottom, isFollowing: false, hasActiveSearch: true) == nil)
  }

  @Test func ignoresTransitionsWhenContentDoesNotOverflow() {
    let initial = ConsoleAutoFollow.Metrics(offsetY: 0, visibleHeight: 400, contentHeight: 200)
    let updated = ConsoleAutoFollow.Metrics(offsetY: 0, visibleHeight: 400, contentHeight: 250)

    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: initial, to: updated, isFollowing: true, hasActiveSearch: false) == nil)
    #expect(
      ConsoleAutoFollow.nextFollowState(
        from: initial, to: updated, isFollowing: false, hasActiveSearch: false) == nil)
  }
}
