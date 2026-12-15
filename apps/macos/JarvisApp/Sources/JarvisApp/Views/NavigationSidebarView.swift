import JarvisClientKit
import SwiftUI

struct NavigationSidebarView: View {
    @Bindable var model: DashboardViewModel
    let compact: Bool
    @Namespace private var selection
    @FocusState private var focused: NavItem?

    var body: some View {
        VStack(spacing: DS.Space.xs) {
            ForEach(NavItem.allCases) { item in
                row(item)
            }
            Spacer(minLength: 0)
            Button {
                withAnimation(DS.Motion.select) { model.compactSidebar.toggle() }
            } label: {
                Image(systemName: compact ? "sidebar.right" : "sidebar.left")
                    .frame(width: 30, height: 30)
                    .foregroundStyle(DS.Palette.textSecondary)
            }
            .buttonStyle(.plain)
            .help(compact ? "Espandi la sidebar" : "Comprimi la sidebar")
            .accessibilityLabel(compact ? "Espandi la sidebar" : "Comprimi la sidebar")
        }
        .padding(.vertical, DS.Space.m)
        .padding(.horizontal, DS.Space.xs)
        .frame(width: compact ? DS.Layout.sidebarCompact : DS.Layout.sidebarWide)
        .background {
            RoundedRectangle(cornerRadius: DS.Radius.panel)
                .fill(DS.Palette.surface.opacity(0.55))
                .overlay(RoundedRectangle(cornerRadius: DS.Radius.panel).stroke(DS.Palette.cyan.opacity(0.25), lineWidth: 1))
        }
        .animation(DS.Motion.select, value: compact)
        .onKeyPress(.downArrow) { step(1); return .handled }
        .onKeyPress(.upArrow) { step(-1); return .handled }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Navigazione")
    }

    private func step(_ d: Int) {
        let all = NavItem.allCases
        guard let i = all.firstIndex(of: model.selected) else { return }
        let n = (i + d + all.count) % all.count
        withAnimation(DS.Motion.select) { model.selected = all[n] }
    }

    @ViewBuilder
    private func row(_ item: NavItem) -> some View {
        let isSel = model.selected == item
        let available = Capabilities.availability(of: item.section) == .available
        Button {
            withAnimation(DS.Motion.select) { model.selected = item }
        } label: {
            HStack(spacing: DS.Space.s) {
                Image(systemName: item.symbol)
                    .font(.system(size: 15))
                    .frame(width: 30)
                if !compact {
                    Text(item.title).font(DS.Typeface.body)
                    Spacer(minLength: 0)
                    if !available {
                        Image(systemName: "lock").font(.system(size: 9)).foregroundStyle(DS.Palette.neutral)
                    }
                }
            }
            .foregroundStyle(isSel ? DS.Palette.cyan : (available ? DS.Palette.textPrimary : DS.Palette.textSecondary))
            .padding(.horizontal, DS.Space.xs)
            .frame(height: 38)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background {
                if isSel {
                    RoundedRectangle(cornerRadius: DS.Radius.control)
                        .fill(DS.Palette.cyan.opacity(0.13))
                        .overlay(RoundedRectangle(cornerRadius: DS.Radius.control).stroke(DS.Palette.cyan.opacity(0.6), lineWidth: 1))
                        .shadow(color: DS.Palette.cyan.opacity(0.3), radius: 6)
                        .matchedGeometryEffect(id: "selection", in: selection)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focused($focused, equals: item)
        .help(available ? item.title : "\(item.title) — non ancora disponibile")
        .accessibilityLabel(available ? item.title : "\(item.title), non disponibile")
        .accessibilityAddTraits(isSel ? .isSelected : [])
        .keyboardShortcut(KeyEquivalent(Character(String(NavItem.allCases.firstIndex(of: item)! + 1))), modifiers: .command)
    }
}
