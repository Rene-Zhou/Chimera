/** 问答界面的异常边界：出错只影响边界内的一条消息或问答栏，不影响阅读界面。 */
import { Component, type ReactNode } from "react";

interface Props {
  /** 内容变化后重新尝试渲染，流式回答的下一次更新可能恢复正常。 */
  resetKey: unknown;
  fallback: ReactNode | ((retry: () => void) => ReactNode);
  onError?: () => void;
  children: ReactNode;
}

interface State {
  failed: boolean;
  resetKey: unknown;
}

export class Boundary extends Component<Props, State> {
  override state: State = { failed: false, resetKey: this.props.resetKey };

  static getDerivedStateFromError(): Partial<State> {
    return { failed: true };
  }

  static getDerivedStateFromProps(props: Props, state: State): State | null {
    return Object.is(props.resetKey, state.resetKey) ? null : { failed: false, resetKey: props.resetKey };
  }

  override componentDidCatch() {
    this.props.onError?.();
  }

  private readonly retry = () => this.setState({ failed: false });

  override render() {
    if (!this.state.failed) return this.props.children;
    const { fallback } = this.props;
    return typeof fallback === "function" ? fallback(this.retry) : fallback;
  }
}
