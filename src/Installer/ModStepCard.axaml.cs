using System;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Interactivity;

namespace BigWalkVRInstaller
{
    public partial class ModStepCard : UserControl
    {
        public static readonly StyledProperty<int> StepProperty = AvaloniaProperty.Register<ModStepCard, int>(nameof(Step), 1);
        public static readonly StyledProperty<string> TitleProperty = AvaloniaProperty.Register<ModStepCard, string>(nameof(Title));
        public static readonly StyledProperty<string> DetailProperty = AvaloniaProperty.Register<ModStepCard, string>(nameof(Detail));
        // null hides the tag
        public static readonly StyledProperty<string> ChannelTagProperty = AvaloniaProperty.Register<ModStepCard, string>(nameof(ChannelTag));
        public static readonly StyledProperty<bool> DoneProperty = AvaloniaProperty.Register<ModStepCard, bool>(nameof(Done));
        public static readonly StyledProperty<InstallState> StateProperty = AvaloniaProperty.Register<ModStepCard, InstallState>(nameof(State));
        public static readonly StyledProperty<string> LabelProperty = AvaloniaProperty.Register<ModStepCard, string>(nameof(Label));
        public static readonly StyledProperty<bool> ShowChannelsProperty = AvaloniaProperty.Register<ModStepCard, bool>(nameof(ShowChannels));
        public static readonly StyledProperty<bool> ActionEnabledProperty = AvaloniaProperty.Register<ModStepCard, bool>(nameof(ActionEnabled), true);
        public static readonly StyledProperty<bool> ShowUninstallProperty = AvaloniaProperty.Register<ModStepCard, bool>(nameof(ShowUninstall));
        // busy hides the actions, progress shows only while something is downloading or installing
        public static readonly StyledProperty<bool> BusyProperty = AvaloniaProperty.Register<ModStepCard, bool>(nameof(Busy));
        public static readonly StyledProperty<bool> ShowProgressProperty = AvaloniaProperty.Register<ModStepCard, bool>(nameof(ShowProgress));
        public static readonly StyledProperty<string> BusyTextProperty = AvaloniaProperty.Register<ModStepCard, string>(nameof(BusyText));
        public static readonly StyledProperty<double> ProgressProperty = AvaloniaProperty.Register<ModStepCard, double>(nameof(Progress));

        public static readonly RoutedEvent<RoutedEventArgs> UninstallClickEvent =
            RoutedEvent.Register<ModStepCard, RoutedEventArgs>(nameof(UninstallClick), RoutingStrategies.Bubble);

        public int Step { get => GetValue(StepProperty); set => SetValue(StepProperty, value); }
        public string Title { get => GetValue(TitleProperty); set => SetValue(TitleProperty, value); }
        public string Detail { get => GetValue(DetailProperty); set => SetValue(DetailProperty, value); }
        public string ChannelTag { get => GetValue(ChannelTagProperty); set => SetValue(ChannelTagProperty, value); }
        public bool Done { get => GetValue(DoneProperty); set => SetValue(DoneProperty, value); }
        public InstallState State { get => GetValue(StateProperty); set => SetValue(StateProperty, value); }
        public string Label { get => GetValue(LabelProperty); set => SetValue(LabelProperty, value); }
        public bool ShowChannels { get => GetValue(ShowChannelsProperty); set => SetValue(ShowChannelsProperty, value); }
        public bool ActionEnabled { get => GetValue(ActionEnabledProperty); set => SetValue(ActionEnabledProperty, value); }
        public bool ShowUninstall { get => GetValue(ShowUninstallProperty); set => SetValue(ShowUninstallProperty, value); }
        public bool Busy { get => GetValue(BusyProperty); set => SetValue(BusyProperty, value); }
        public bool ShowProgress { get => GetValue(ShowProgressProperty); set => SetValue(ShowProgressProperty, value); }
        public string BusyText { get => GetValue(BusyTextProperty); set => SetValue(BusyTextProperty, value); }
        public double Progress { get => GetValue(ProgressProperty); set => SetValue(ProgressProperty, value); }

        // the install action's events bubble out of the card, Source is the action
        public event EventHandler<RoutedEventArgs> Click { add => AddHandler(InstallAction.ClickEvent, value); remove => RemoveHandler(InstallAction.ClickEvent, value); }
        public event EventHandler<RoutedEventArgs> ChannelsClick { add => AddHandler(InstallAction.ChannelsClickEvent, value); remove => RemoveHandler(InstallAction.ChannelsClickEvent, value); }
        public event EventHandler<RoutedEventArgs> UninstallClick { add => AddHandler(UninstallClickEvent, value); remove => RemoveHandler(UninstallClickEvent, value); }

        public ModStepCard()
        {
            InitializeComponent();
            Apply();
        }

        // every property declared here changes the card
        protected override void OnPropertyChanged(AvaloniaPropertyChangedEventArgs change)
        {
            base.OnPropertyChanged(change);
            if (change.Property.OwnerType == typeof(ModStepCard)) Apply();
        }

        void Apply()
        {
            BadgeText.Tag = Step.ToString();
            StepBadge.Set(Badge, BadgeText, Done);
            TitleText.Text = Title;
            DetailText.Text = Detail;
            ChannelTagText.Text = ChannelTag;
            ChannelTagBorder.IsVisible = ChannelTag != null;
            UninstallButton.IsVisible = ShowUninstall && !Busy;
            Action.IsVisible = !Busy;
            Action.State = State;
            Action.Label = Label;
            Action.ShowChannels = ShowChannels;
            Action.ActionEnabled = ActionEnabled;
            ProgressPanel.IsVisible = ShowProgress;
            ProgressText.Text = BusyText;
            ProgressBar.Value = Progress;
        }

        void Uninstall_Click(object sender, RoutedEventArgs e) => RaiseEvent(new RoutedEventArgs(UninstallClickEvent, this));
    }
}
