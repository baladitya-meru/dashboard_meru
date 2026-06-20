export interface NavItem {
  id: string;
  label: string;
  icon: string;
  /** Grafana dashboard uid; when set, the view embeds Grafana instead of native. */
  grafana?: string;
  /** Menu section this item belongs to. */
  section: string;
}

export interface NavSection {
  id: string;
  label: string;
}

export function Sidebar({
  sections,
  items,
  activeId,
  collapsed,
  onToggle,
  onSelect,
}: {
  sections: NavSection[];
  items: NavItem[];
  activeId: string;
  collapsed: boolean;
  onToggle: () => void;
  onSelect: (id: string) => void;
}) {
  return (
    <nav className={"sidebar" + (collapsed ? " collapsed" : "")}>
      <div className="brand" title="Trading terminal">
        <span className="brand-mark">◧</span>
        {!collapsed && <span className="brand-text">Terminal</span>}
      </div>
      <div className="nav-items">
        {sections.map((sec) => (
          <div key={sec.id} className="nav-section">
            {collapsed ? (
              <div className="nav-section-divider" />
            ) : (
              <div className="nav-section-label">{sec.label}</div>
            )}
            {items
              .filter((it) => it.section === sec.id)
              .map((it) => (
                <button
                  key={it.id}
                  className={"nav-item" + (activeId === it.id ? " active" : "")}
                  onClick={() => onSelect(it.id)}
                  title={it.label}
                >
                  <span className="nav-ic">{it.icon}</span>
                  {!collapsed && <span className="nav-label">{it.label}</span>}
                </button>
              ))}
          </div>
        ))}
      </div>
      <button className="nav-toggle" onClick={onToggle} title={collapsed ? "Expand" : "Collapse"}>
        {collapsed ? "»" : "«"}
      </button>
    </nav>
  );
}
