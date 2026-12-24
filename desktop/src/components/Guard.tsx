import { Component, type ReactNode } from 'react';

/** Keeps a fault in one part of the window from emptying all of it. It tries again when `on` changes. */
export class Guard extends Component<{ on: string | null; children: ReactNode }, { fault: string | null }> {
  state = { fault: null };

  static getDerivedStateFromError(error: unknown) {
    return { fault: error instanceof Error ? error.message : String(error) };
  }

  componentDidUpdate(before: { on: string | null }) {
    if (before.on !== this.props.on && this.state.fault !== null) this.setState({ fault: null });
  }

  render() {
    if (this.state.fault === null) return this.props.children;
    return (
      <div className="guard" role="alert">
        <strong>This part could not be shown</strong>
        <p>Your chats and files are safe. Try again; if it stays, use “Report a problem” in the menu.</p>
        <code>{this.state.fault}</code>
        <button className="btn sm" onClick={() => this.setState({ fault: null })}>Try again</button>
      </div>
    );
  }
}
